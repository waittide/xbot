use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use prost::Message;
use qrcode::QrCode;
use qrcode::render::svg;
use serde::{Deserialize, Serialize};

use super::vault::{BotInfo, BotKeystore};
use crate::app_info::BotAppInfo;
use crate::binary::{BinaryReader, BinaryWriter, Prefix};
use crate::crypto::tea::{tea_decrypt, tea_encrypt};
use crate::error::{NtqqError, Result};
use crate::proto::login::{QrDevInfo, QrExtInfo, QrGenInfo, ThirdPartyLoginResponse};

pub const WTLOGIN_SERVER_PUB_HEX: &str = "04928D8850673088B343264E0C6BACB8496D697799F37211DEB25BB73906CB089FEA9639B4E0260498B51A992D50813DA8";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QrCodeState {
    Confirmed,
    Expired,
    WaitingForScan,
    WaitingForConfirm,
    Canceled,
    Invalid,
    Unknown(u8),
}

impl QrCodeState {
    pub fn from_code(code: u8) -> Self {
        match code {
            0 => Self::Confirmed,
            17 => Self::Expired,
            48 => Self::WaitingForScan,
            53 => Self::WaitingForConfirm,
            54 => Self::Canceled,
            144 => Self::Invalid,
            other => Self::Unknown(other),
        }
    }
}

#[derive(Debug, Clone)]
pub struct QrCodeFetchResult {
    pub qr_svg: String,
    pub qr_url: String,
}

#[derive(Debug, Clone)]
pub struct QrCodeQueryResult {
    pub state: QrCodeState,
    pub uin: Option<i64>,
}

pub fn render_qr_svg(content: &str) -> String {
    match QrCode::new(content.as_bytes()) {
        Ok(code) => code
            .render()
            .min_dimensions(240, 240)
            .dark_color(svg::Color("#191c20"))
            .light_color(svg::Color("#ffffff"))
            .build(),
        Err(_) => String::new(),
    }
}

pub fn write_tlv(w: &mut BinaryWriter, tag: u16, body: &[u8]) {
    w.write_u16(tag);
    w.write_u16(body.len() as u16);
    w.write_bytes(body);
}

pub fn read_tlv_map(r: &mut BinaryReader<'_>, count: usize) -> Result<HashMap<u16, Vec<u8>>> {
    let mut map = HashMap::with_capacity(count);
    for _ in 0..count {
        let tag = r.read_u16()?;
        let val = r.read_bytes_with_prefix(Prefix::U16Len)?;
        map.insert(tag, val);
    }
    Ok(map)
}

impl BotKeystore {
    pub(crate) fn wtlogin_share_key(&self) -> Result<Vec<u8>> {
        let svr_pub = hex::decode(WTLOGIN_SERVER_PUB_HEX)
            .map_err(|e| NtqqError::Crypto(format!("invalid WtLogin server pub hex: {e}")))?;
        self.state.secp192k1.key_exchange(&svr_pub, true)
    }

    pub(crate) fn build_wtlogin_packet(
        &self,
        app_info: &BotAppInfo,
        command: u16,
        encrypt_method: u8,
        inner_plain: &[u8],
    ) -> Result<Vec<u8>> {
        let share_key = self.wtlogin_share_key()?;
        let encrypted_body = tea_encrypt(inner_plain, &share_key)?;
        let cli_pub = self.state.secp192k1.pack_public(true);

        let mut w = BinaryWriter::with_capacity(encrypted_body.len() + 96);
        w.write_u8(0x02);
        w.enter_barrier_u16();
        w.write_u16(8001);
        w.write_u16(command);
        w.write_u16(0);
        w.write_u32(self.uin as u32);
        w.write_u8(3);
        w.write_u8(encrypt_method);
        w.write_i32(0);
        w.write_u8(2);
        w.write_u16(0);
        w.write_u16(app_info.app_client_version);
        w.write_i32(0);

        // EncryptHead (useWtSession = false)
        w.write_u8(1);
        w.write_u8(1);
        let mut random_key = [0u8; 16];
        let rk_src = &self.sigs.random_key;
        let copy_len = rk_src.len().min(16);
        random_key[..copy_len].copy_from_slice(&rk_src[..copy_len]);
        w.write_bytes(&random_key);
        w.write_u16(0x0102);
        w.write_bytes_with_prefix(&cli_pub, Prefix::U16Len);

        w.write_bytes(&encrypted_body);
        w.exit_barrier_u16(true, 2);
        w.write_u8(0x03);
        Ok(w.into_vec())
    }

    pub(crate) fn parse_wtlogin_packet(&self, raw: &[u8]) -> Result<(u16, u8, Vec<u8>)> {
        if raw.len() < 18 || raw[0] != 0x02 || raw[raw.len() - 1] != 0x03 {
            return Err(NtqqError::Packet(
                "invalid WtLogin packet STX/ETX".to_string(),
            ));
        }
        let mut r = BinaryReader::new(raw);
        let _stx = r.read_u8()?;
        let total_len = r.read_u16()? as usize;
        if total_len != raw.len() {
            return Err(NtqqError::Packet(format!(
                "WtLogin length mismatch: header={total_len}, actual={}",
                raw.len()
            )));
        }

        let _ver = r.read_u16()?;
        let command = r.read_u16()?;
        let _seq = r.read_u16()?;
        let _uin = r.read_u32()?;
        let _flag = r.read_u8()?;
        let encrypt_type = r.read_u8()?;
        let state = r.read_u8()?;
        let cipher_len = r.remaining().saturating_sub(1);
        let cipher = r.read_slice(cipher_len)?;

        let share_key = self.wtlogin_share_key()?;
        let decrypted = match encrypt_type {
            0 => {
                let key = if state == 180 && self.sigs.random_key.len() == 16 {
                    self.sigs.random_key.as_slice()
                } else {
                    share_key.as_slice()
                };
                tea_decrypt(cipher, key)?
            }
            3 => tea_decrypt(cipher, &self.sigs.wt_session_ticket_key)?,
            4 => {
                let outer_plain = tea_decrypt(cipher, &share_key)?;
                let mut or = BinaryReader::new(&outer_plain);
                let svr_ecdh_pub = or.read_bytes_with_prefix(Prefix::U16Len)?;
                let inner_key = self.state.secp192k1.key_exchange(&svr_ecdh_pub, true)?;
                tea_decrypt(or.remaining_slice(), &inner_key)?
            }
            other => {
                return Err(NtqqError::Packet(format!(
                    "unsupported WtLogin response encrypt_type: {other}"
                )));
            }
        };

        Ok((command, state, decrypted))
    }

    fn build_code2d_packet(
        &self,
        app_info: &BotAppInfo,
        trans_emp_cmd: u16,
        inner_payload: &[u8],
    ) -> Result<Vec<u8>> {
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as u32;

        let mut req_body = BinaryWriter::with_capacity(inner_payload.len() + 64);
        req_body.write_u32(now_secs);
        req_body.write_u8(0x02);
        req_body.enter_barrier_u16();
        req_body.write_u16(trans_emp_cmd);
        req_body.write_bytes(&[0u8; 21]);
        req_body.write_u8(0x03);
        req_body.write_u16(0);
        req_body.write_u16(0x0032);
        req_body.write_i32(0);
        req_body.write_i64(self.uin);
        req_body.write_bytes(inner_payload);
        req_body.exit_barrier_u16(true, 2);
        req_body.write_u8(0x03);
        let req_bytes = req_body.into_vec();

        let mut plain = BinaryWriter::with_capacity(req_bytes.len() + 32);
        plain.write_u8(0x00);
        plain.write_u16(req_bytes.len() as u16);
        plain.write_i32(app_info.app_id);
        plain.write_u32(0x0000_0072);
        plain.write_u16(0);
        plain.write_u8(0);
        plain.write_bytes(&req_bytes);

        self.build_wtlogin_packet(app_info, 0x0812, 0x87, plain.as_slice())
    }

    fn parse_code2d_packet(&self, raw: &[u8]) -> Result<(u16, Vec<u8>)> {
        let (_cmd, _state, body) = self.parse_wtlogin_packet(raw)?;
        if body.len() < 5 {
            return Err(NtqqError::Packet("Code2d response too short".to_string()));
        }
        let encrypt = body[1];
        let layer_len = u16::from_be_bytes([body[2], body[3]]) as usize;
        if 5 + layer_len > body.len() {
            return Err(NtqqError::Packet(
                "Code2d layer_len exceeds buffer".to_string(),
            ));
        }
        let layer_raw = &body[5..5 + layer_len];
        let span = if encrypt == 1 {
            tea_decrypt(layer_raw, &self.sigs.st_key)?
        } else {
            layer_raw.to_vec()
        };

        let mut r = BinaryReader::new(&span);
        let _header = r.read_u8()?;
        let _len = r.read_u16()?;
        let trans_emp_cmd = r.read_u16()?;
        r.skip(21)?;
        let _flag = r.read_u8()?;
        let _retry = r.read_u16()?;
        let _ver = r.read_u16()?;
        let _seq = r.read_u32()?;
        let _uin = r.read_i64()?;
        let remaining = r.remaining_slice();
        let payload = if remaining.last() == Some(&0x03) {
            &remaining[..remaining.len() - 1]
        } else {
            remaining
        };
        Ok((trans_emp_cmd, payload.to_vec()))
    }

    pub(crate) fn build_trans_emp_31(
        &self,
        app_info: &BotAppInfo,
        unusual_sig: Option<&[u8]>,
    ) -> Result<Vec<u8>> {
        let mut tlvs: Vec<(u16, Vec<u8>)> = Vec::with_capacity(8);

        if let Some(sig) = unusual_sig {
            tlvs.push((0x0011, sig.to_vec()));
        }

        // TLV 0x16
        {
            let mut t = BinaryWriter::new();
            t.write_u32(0);
            t.write_i32(app_info.app_id);
            t.write_i32(app_info.sub_app_id);
            t.write_bytes(&self.guid);
            t.write_str_with_prefix(&app_info.package_name, Prefix::U16Len);
            t.write_str_with_prefix(&app_info.pt_version, Prefix::U16Len);
            t.write_str_with_prefix(&app_info.package_name, Prefix::U16Len);
            tlvs.push((0x0016, t.into_vec()));
        }

        // TLV 0x1B
        {
            let mut t = BinaryWriter::new();
            t.write_u32(0);
            t.write_u32(0);
            t.write_u32(3);
            t.write_u32(4);
            t.write_u32(72);
            t.write_u32(2);
            t.write_u32(2);
            t.write_u16(0);
            tlvs.push((0x001B, t.into_vec()));
        }

        // TLV 0x1D
        {
            let mut t = BinaryWriter::new();
            t.write_u8(1);
            t.write_u32(app_info.sdk_info.misc_bit_map);
            t.write_u32(0);
            t.write_u8(0);
            tlvs.push((0x001D, t.into_vec()));
        }

        tlvs.push((0x0033, self.guid.clone()));
        tlvs.push((0x0035, app_info.sso_version.to_be_bytes().to_vec()));
        tlvs.push((0x0066, app_info.sso_version.to_be_bytes().to_vec()));

        let d1 = QrExtInfo {
            dev_info: Some(QrDevInfo {
                dev_type: app_info.os.clone(),
                dev_name: self.device_name.clone(),
            }),
            qr_url: String::new(),
            qr_sig: String::new(),
            gen_info: Some(QrGenInfo { field6: 1 }),
        }
        .encode_to_vec();
        tlvs.push((0x00D1, d1));

        let mut inner = BinaryWriter::new();
        inner.write_u16(0);
        inner.write_i32(app_info.app_id);
        inner.write_u64(0);
        inner.write_u8(0);
        inner.write_u16(0);
        inner.write_u16(tlvs.len() as u16);
        for (tag, val) in &tlvs {
            write_tlv(&mut inner, *tag, val);
        }

        self.build_code2d_packet(app_info, 0x0031, inner.as_slice())
    }

    pub(crate) fn parse_trans_emp_31(&mut self, raw: &[u8]) -> Result<QrCodeFetchResult> {
        let (_cmd, payload) = self.parse_code2d_packet(raw)?;
        let mut r = BinaryReader::new(&payload);
        let _dummy = r.read_i16()?;
        let _app_id = r.read_i32()?;
        let ret_code = r.read_u8()?;
        if ret_code != 0 {
            return Err(NtqqError::Auth(format!(
                "TransEmp31 failed with ret_code={ret_code}"
            )));
        }
        let qr_sig = r.read_bytes_with_prefix(Prefix::U16Len)?;
        let tlv_count = r.read_u16()? as usize;
        let tlvs = read_tlv_map(&mut r, tlv_count)?;

        let qr_url = tlvs
            .get(&0x00D1)
            .and_then(|b| QrExtInfo::decode(b.as_slice()).ok())
            .map(|ext| ext.qr_url)
            .unwrap_or_default();
        let qr_svg = if qr_url.is_empty() {
            String::new()
        } else {
            render_qr_svg(&qr_url)
        };

        self.state.qr_sig = Some(qr_sig);
        Ok(QrCodeFetchResult { qr_svg, qr_url })
    }

    pub(crate) fn build_trans_emp_12(&self, app_info: &BotAppInfo) -> Result<Vec<u8>> {
        let qr_sig = self
            .state
            .qr_sig
            .as_deref()
            .ok_or_else(|| NtqqError::Auth("missing qr_sig for TransEmp12".to_string()))?;

        let mut inner = BinaryWriter::new();
        inner.write_u16(0);
        inner.write_i32(app_info.app_id);
        inner.write_bytes_with_prefix(qr_sig, Prefix::U16Len);
        inner.write_u64(0);
        inner.write_u8(0);
        inner.write_u16(0);
        inner.write_u16(0);

        self.build_code2d_packet(app_info, 0x0012, inner.as_slice())
    }

    pub(crate) fn parse_trans_emp_12(&mut self, raw: &[u8]) -> Result<QrCodeQueryResult> {
        let (_cmd, payload) = self.parse_code2d_packet(raw)?;
        let mut r = BinaryReader::new(&payload);
        let _dummy = r.read_i16()?;
        let _app_id = r.read_i32()?;
        let ret_code = r.read_u8()?;
        let state = QrCodeState::from_code(ret_code);

        if state == QrCodeState::Confirmed {
            let uin = r.read_i64()?;
            let _retry = r.read_i32()?;
            let tlv_count = r.read_u16()? as usize;
            let tlvs = read_tlv_map(&mut r, tlv_count)?;

            self.uin = uin;
            if let Some(a1) = tlvs.get(&0x0018) {
                self.sigs.a1 = a1.clone();
            }
            if let Some(no_pic_sig) = tlvs.get(&0x0019) {
                self.sigs.no_pic_sig = no_pic_sig.clone();
            }
            if let Some(tgtgt) = tlvs.get(&0x001E) {
                self.sigs.tgtgt_key = tgtgt.clone();
            }
            return Ok(QrCodeQueryResult {
                state,
                uin: Some(uin),
            });
        }

        let maybe_uin = if state == QrCodeState::WaitingForConfirm && r.remaining() >= 8 {
            r.read_i64().ok().filter(|&u| u > 0)
        } else {
            None
        };

        Ok(QrCodeQueryResult {
            state,
            uin: maybe_uin,
        })
    }

    pub(crate) fn build_wtlogin_0810_qrcode(&self, app_info: &BotAppInfo) -> Result<Vec<u8>> {
        let mut tlvs: Vec<(u16, Vec<u8>)> = Vec::with_capacity(15);

        tlvs.push((0x0106, self.sigs.a1.clone()));

        // 0x0144 = TEA(count=4 + 0x16E + 0x147 + 0x128 + 0x124, tgtgt_key)
        {
            let mut inner = BinaryWriter::new();
            inner.write_u16(4);

            write_tlv(&mut inner, 0x016E, self.device_name.as_bytes());

            let mut t147 = BinaryWriter::new();
            t147.write_i32(app_info.app_id);
            t147.write_str_with_prefix(&app_info.pt_version, Prefix::U16Len);
            t147.write_bytes_with_prefix(&app_info.apk_signature_md5, Prefix::U16Len);
            write_tlv(&mut inner, 0x0147, t147.as_slice());

            let mut t128 = BinaryWriter::new();
            t128.write_u16(0);
            t128.write_u8(0);
            t128.write_u8(0);
            t128.write_u8(0);
            t128.write_u32(0);
            t128.write_str_with_prefix(&app_info.os, Prefix::U16Len);
            t128.write_bytes_with_prefix(&self.guid, Prefix::U16Len);
            t128.write_u16(0);
            write_tlv(&mut inner, 0x0128, t128.as_slice());

            write_tlv(&mut inner, 0x0124, &[0u8; 12]);
            let encrypted_144 = tea_encrypt(inner.as_slice(), &self.sigs.tgtgt_key)?;
            tlvs.push((0x0144, encrypted_144));
        }

        // 0x0116
        {
            let mut t = BinaryWriter::new();
            t.write_u8(0);
            t.write_u32(app_info.sdk_info.misc_bit_map);
            t.write_u32(app_info.sdk_info.sub_sig_map);
            t.write_u8(0);
            tlvs.push((0x0116, t.into_vec()));
        }

        // 0x0142
        {
            let mut t = BinaryWriter::new();
            t.write_u16(0);
            t.write_str_with_prefix(&app_info.package_name, Prefix::U16Len);
            tlvs.push((0x0142, t.into_vec()));
        }

        tlvs.push((0x0145, self.guid.clone()));

        // 0x0018
        {
            let mut t = BinaryWriter::new();
            t.write_i16(0);
            t.write_u32(5);
            t.write_u32(0);
            t.write_u32(8001);
            t.write_u32(self.uin as u32);
            t.write_i16(0);
            t.write_i16(0);
            tlvs.push((0x0018, t.into_vec()));
        }

        // 0x0141
        {
            let mut t = BinaryWriter::new();
            t.write_u16(0);
            t.write_str_with_prefix("Unknown", Prefix::U16Len);
            t.write_u32(0);
            tlvs.push((0x0141, t.into_vec()));
        }

        // 0x0177
        {
            let mut t = BinaryWriter::new();
            t.write_u8(1);
            t.write_i32(0);
            t.write_str_with_prefix(&app_info.sdk_info.sdk_version, Prefix::U16Len);
            tlvs.push((0x0177, t.into_vec()));
        }

        tlvs.push((0x0191, vec![0u8]));

        // 0x0100
        {
            let mut t = BinaryWriter::new();
            t.write_u16(0);
            t.write_i32(5);
            t.write_i32(app_info.app_id);
            t.write_i32(app_info.sub_app_id);
            t.write_i32(app_info.app_client_version as i32);
            t.write_u32(app_info.sdk_info.main_sig_map);
            tlvs.push((0x0100, t.into_vec()));
        }

        // 0x0107
        {
            let mut t = BinaryWriter::new();
            t.write_u16(1);
            t.write_u8(0x0D);
            t.write_u16(0);
            t.write_u8(1);
            tlvs.push((0x0107, t.into_vec()));
        }

        tlvs.push((0x0318, Vec::new()));
        tlvs.push((0x016A, self.sigs.no_pic_sig.clone()));
        tlvs.push((0x0166, vec![5u8]));

        // 0x0521
        {
            let mut t = BinaryWriter::new();
            t.write_i32(0x13);
            t.write_str_with_prefix("basicim", Prefix::U16Len);
            tlvs.push((0x0521, t.into_vec()));
        }

        let mut payload = BinaryWriter::new();
        payload.write_u16(0x0009);
        payload.write_u16(tlvs.len() as u16);
        for (tag, val) in &tlvs {
            write_tlv(&mut payload, *tag, val);
        }

        self.build_wtlogin_packet(app_info, 0x0810, 0x87, payload.as_slice())
    }

    pub(crate) fn parse_wtlogin_0810(&mut self, raw: &[u8]) -> Result<()> {
        let (_cmd, _outer_state, plain) = self.parse_wtlogin_packet(raw)?;
        let mut r = BinaryReader::new(&plain);
        let _internal_cmd = r.read_u16()?;
        let state = r.read_u8()?;
        let tlv_count = r.read_u16()? as usize;
        let tlvs = read_tlv_map(&mut r, tlv_count)?;

        if let Some(err_tlv) = tlvs.get(&0x0146) {
            let mut er = BinaryReader::new(err_tlv);
            let _err_code = er.read_u32().unwrap_or(0);
            let title = er.read_str_with_prefix(Prefix::U16Len).unwrap_or_default();
            let message = er.read_str_with_prefix(Prefix::U16Len).unwrap_or_default();
            return Err(NtqqError::WtLogin {
                state,
                title,
                message,
            });
        }

        if state != 0 {
            return Err(NtqqError::WtLogin {
                state,
                title: "WtLoginError".to_string(),
                message: format!("WtLogin 0x0810 returned non-zero state {state}"),
            });
        }

        let tlv119 = tlvs
            .get(&0x0119)
            .ok_or_else(|| NtqqError::Auth("WtLogin 0x0810 missing TLV 0x119".to_string()))?;
        let decrypted_119 = tea_decrypt(tlv119, &self.sigs.tgtgt_key)?;
        let mut ir = BinaryReader::new(&decrypted_119);
        let inner_count = ir.read_u16()? as usize;
        let sig_tlvs = read_tlv_map(&mut ir, inner_count)?;

        if let Some(v) = sig_tlvs.get(&0x0103) {
            self.sigs.st_web = v.clone();
        }
        if let Some(v) = sig_tlvs.get(&0x0106) {
            self.sigs.a1 = v.clone();
        }
        if let Some(v) = sig_tlvs.get(&0x0108) {
            self.sigs.ksid = v.clone();
        }
        if let Some(v) = sig_tlvs.get(&0x010A) {
            self.sigs.a2 = v.clone();
        }
        if let Some(v) = sig_tlvs.get(&0x010C) {
            self.sigs.a1_key = v.clone();
        }
        if let Some(v) = sig_tlvs.get(&0x010D) {
            self.sigs.a2_key = v.clone();
        }
        if let Some(v) = sig_tlvs.get(&0x010E) {
            self.sigs.st_key = v.clone();
        }
        if let Some(v) = sig_tlvs.get(&0x0114) {
            self.sigs.st = v.clone();
        }
        if let Some(v) = sig_tlvs.get(&0x011A) {
            let mut br = BinaryReader::new(v);
            if let (Ok(_face), Ok(age), Ok(gender), Ok(name)) = (
                br.read_u16(),
                br.read_u8(),
                br.read_u8(),
                br.read_str_with_prefix(Prefix::U8Len),
            ) {
                self.info = Some(BotInfo { age, gender, name });
            }
        }
        if let Some(v) = sig_tlvs.get(&0x0120) {
            self.sigs.skey = v.clone();
        }
        if let Some(v) = sig_tlvs.get(&0x0133) {
            self.sigs.wt_session_ticket = v.clone();
        }
        if let Some(v) = sig_tlvs.get(&0x0134) {
            self.sigs.wt_session_ticket_key = v.clone();
        }
        if let Some(v) = sig_tlvs.get(&0x0143) {
            self.sigs.d2 = v.clone();
            self.touch_credentials_updated_at();
        }
        if let Some(v) = sig_tlvs.get(&0x016A) {
            self.sigs.no_pic_sig = v.clone();
        }
        if let Some(v) = sig_tlvs.get(&0x016D) {
            self.sigs.super_key = v.clone();
        }
        if let Some(v) = sig_tlvs.get(&0x0305) {
            self.sigs.d2_key = v.clone();
        }
        if let Some(v) = sig_tlvs.get(&0x0512) {
            self.sigs.pskey.clear();
            let mut pr = BinaryReader::new(v);
            if let Ok(cnt) = pr.read_u16() {
                for _ in 0..cnt {
                    if let (Ok(domain), Ok(pskey), Ok(_pt4)) = (
                        pr.read_str_with_prefix(Prefix::U16Len),
                        pr.read_str_with_prefix(Prefix::U16Len),
                        pr.read_str_with_prefix(Prefix::U16Len),
                    ) && !domain.is_empty()
                        && !pskey.is_empty()
                    {
                        self.sigs.pskey.insert(domain, pskey);
                    }
                }
            }
        }
        if let Some(v) = sig_tlvs.get(&0x0543)
            && let Ok(tp) = ThirdPartyLoginResponse::decode(v.as_slice())
            && let Some(ci) = tp.common_info
            && let Some(nt) = ci.rsp_nt
            && !nt.uid.is_empty()
        {
            self.uid = nt.uid;
        }

        Ok(())
    }
}
