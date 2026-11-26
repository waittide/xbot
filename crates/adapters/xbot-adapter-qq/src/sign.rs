use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::Duration;

use async_trait::async_trait;
use prost::Message;
use serde::{Deserialize, Serialize};

use crate::error::Result;

#[derive(Clone, PartialEq, Message)]
pub struct SsoSecureInfo {
    #[prost(bytes = "vec", optional, tag = "1")]
    pub sec_sign: Option<Vec<u8>>,
    #[prost(bytes = "vec", optional, tag = "2")]
    pub sec_token: Option<Vec<u8>>,
    #[prost(bytes = "vec", optional, tag = "3")]
    pub sec_extra: Option<Vec<u8>>,
}

#[async_trait]
pub trait BotSignProvider: Send + Sync {
    fn is_whitelist_command(&self, cmd: &str) -> bool {
        WHITELIST_COMMANDS.contains(cmd)
    }

    async fn get_sec_sign(
        &self,
        uin: i64,
        cmd: &str,
        seq: i32,
        body: &[u8],
    ) -> Result<Option<SsoSecureInfo>>;
}

#[derive(Debug, Clone)]
pub struct DefaultSignProvider {
    url: String,
    client: reqwest::Client,
}

#[derive(Serialize)]
struct SignRequest<'a> {
    cmd: &'a str,
    seq: i32,
    src: String,
}

#[derive(Deserialize)]
struct SignResponse {
    value: SignValue,
}

#[derive(Deserialize)]
struct SignValue {
    #[serde(default)]
    sign: String,
    #[serde(default)]
    token: String,
    #[serde(default)]
    extra: String,
}

impl DefaultSignProvider {
    pub fn new(url: impl Into<String>) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_default();
        Self {
            url: url.into(),
            client,
        }
    }

    pub fn linux_default(app_client_version: u16) -> Self {
        Self::new(format!(
            "https://sign.lagrangecore.org/api/sign/{app_client_version}"
        ))
    }

    pub fn url(&self) -> &str {
        &self.url
    }
}

#[async_trait]
impl BotSignProvider for DefaultSignProvider {
    async fn get_sec_sign(
        &self,
        _uin: i64,
        cmd: &str,
        seq: i32,
        body: &[u8],
    ) -> Result<Option<SsoSecureInfo>> {
        if !self.is_whitelist_command(cmd) || self.url.is_empty() {
            return Ok(None);
        }

        let payload = SignRequest {
            cmd,
            seq,
            src: hex::encode_upper(body),
        };

        let resp = match self.client.post(&self.url).json(&payload).send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                tracing::warn!("sign provider returned HTTP {} for {}", r.status(), cmd);
                return Ok(None);
            }
            Err(e) => {
                tracing::warn!("sign provider request failed for {}: {}", cmd, e);
                return Ok(None);
            }
        };

        let parsed: SignResponse = match resp.json().await {
            Ok(v) => v,
            Err(e) => {
                tracing::warn!("failed to decode sign provider response for {}: {}", cmd, e);
                return Ok(None);
            }
        };

        let decode_opt = |h: &str| -> Option<Vec<u8>> {
            if h.is_empty() {
                None
            } else {
                hex::decode(h).ok()
            }
        };

        Ok(Some(SsoSecureInfo {
            sec_sign: decode_opt(&parsed.value.sign),
            sec_token: decode_opt(&parsed.value.token),
            sec_extra: decode_opt(&parsed.value.extra),
        }))
    }
}

/// Commands requiring SSO signature (aligned with `Lagrange.Core/Common/BotSignProvider.cs`).
pub static WHITELIST_COMMANDS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    HashSet::from([
        "AvatarInfoSvr.QQHeadUrlReq",
        "ConfigPushSvc.PushResp",
        "ConnAuthSvr.fast_qq_login",
        "ConnAuthSvr.get_app_info",
        "ConnAuthSvr.get_app_info_emp",
        "ConnAuthSvr.get_auth_api_list",
        "ConnAuthSvr.get_auth_api_list_emp",
        "ConnAuthSvr.sdk_auth_api",
        "ConnAuthSvr.sdk_auth_api_emp",
        "HttpConn.0x6ff_501",
        "IncreaseURLSvr.QQHeadUrlReq",
        "MessageSvc.PbBindUinGetMsg",
        "MessageSvc.PbGetGroupMsg",
        "MessageSvc.PbGetMsg",
        "MessageSvc.PbGetRoamMsg",
        "MessageSvc.PbSendMsg",
        "MsgProxy.SendMsg",
        "OidbSvc.0x480_9",
        "OidbSvc.0x480_9_IMCore",
        "OidbSvc.0x4ff_9",
        "OidbSvc.0x4ff_9_IMCore",
        "OidbSvc.0x56c_6",
        "OidbSvc.0x570_8",
        "OidbSvc.0x5d0_1",
        "OidbSvc.0x5eb_15",
        "OidbSvc.0x5eb_22",
        "OidbSvc.0x5eb_42073",
        "OidbSvc.0x5eb_42261",
        "OidbSvc.0x5eb_43",
        "OidbSvc.0x5eb_96",
        "OidbSvc.0x5eb_99",
        "OidbSvc.0x5eb_common",
        "OidbSvc.0x6d6_0",
        "OidbSvc.0x6d6_2",
        "OidbSvc.0x6d6_3",
        "OidbSvc.0x6d7_0",
        "OidbSvc.0x6d9_4",
        "OidbSvc.0x758_0",
        "OidbSvc.0x758_1",
        "OidbSvc.0x787_0",
        "OidbSvc.0x787_1",
        "OidbSvc.0x787_11",
        "OidbSvc.0x852_35",
        "OidbSvc.0x852_48",
        "OidbSvc.0x88d_0",
        "OidbSvc.0x88d_1",
        "OidbSvc.0x88d_7",
        "OidbSvc.0x899_0",
        "OidbSvc.0x899_9",
        "OidbSvc.0x89a_0",
        "OidbSvc.0x8a0_0",
        "OidbSvc.0x8a1_0",
        "OidbSvc.0x8a1_7",
        "OidbSvc.0xb77_9",
        "OidbSvc.0xdc2_9",
        "OidbSvcTrpcTcp.0x1017_1",
        "OidbSvcTrpcTcp.0x101b_1",
        "OidbSvcTrpcTcp.0x101e_1",
        "OidbSvcTrpcTcp.0x101e_2",
        "OidbSvcTrpcTcp.0x102a_0",
        "OidbSvcTrpcTcp.0x102a_1",
        "OidbSvcTrpcTcp.0x102a_3",
        "OidbSvcTrpcTcp.0x105b_1",
        "OidbSvcTrpcTcp.0x1092_0",
        "OidbSvcTrpcTcp.0x10c0_1",
        "OidbSvcTrpcTcp.0x10c0_2",
        "OidbSvcTrpcTcp.0x10c8_1",
        "OidbSvcTrpcTcp.0x10c8_2",
        "OidbSvcTrpcTcp.0x10d8_1",
        "OidbSvcTrpcTcp.0x10db_1",
        "OidbSvcTrpcTcp.0x10e4_1",
        "OidbSvcTrpcTcp.0x10ed_1",
        "OidbSvcTrpcTcp.0x10f4_1",
        "OidbSvcTrpcTcp.0x1100_1",
        "OidbSvcTrpcTcp.0x1102_1",
        "OidbSvcTrpcTcp.0x1103_1",
        "OidbSvcTrpcTcp.0x1105_1",
        "OidbSvcTrpcTcp.0x1107_1",
        "OidbSvcTrpcTcp.0x110d_1",
        "OidbSvcTrpcTcp.0x112a_1",
        "OidbSvcTrpcTcp.0x112a_2",
        "OidbSvcTrpcTcp.0x112e_1",
        "OidbSvcTrpcTcp.0x1130_1",
        "OidbSvcTrpcTcp.0x116c_1",
        "OidbSvcTrpcTcp.0x116d_1",
        "OidbSvcTrpcTcp.0x1194_1",
        "OidbSvcTrpcTcp.0x11c4_100",
        "OidbSvcTrpcTcp.0x11c4_200",
        "OidbSvcTrpcTcp.0x11c5_100",
        "OidbSvcTrpcTcp.0x11c5_200",
        "OidbSvcTrpcTcp.0x11e9_100",
        "OidbSvcTrpcTcp.0x11e9_200",
        "OidbSvcTrpcTcp.0x11ea_100",
        "OidbSvcTrpcTcp.0x11ea_200",
        "OidbSvcTrpcTcp.0x11ec_1",
        "OidbSvcTrpcTcp.0x121e_0",
        "OidbSvcTrpcTcp.0x1224_0",
        "OidbSvcTrpcTcp.0x1225_0",
        "OidbSvcTrpcTcp.0x123c_1",
        "OidbSvcTrpcTcp.0x1250_0",
        "OidbSvcTrpcTcp.0x1258_1",
        "OidbSvcTrpcTcp.0x125b_500",
        "OidbSvcTrpcTcp.0x1262_19",
        "OidbSvcTrpcTcp.0x126d_100",
        "OidbSvcTrpcTcp.0x126d_200",
        "OidbSvcTrpcTcp.0x126e_100",
        "OidbSvcTrpcTcp.0x126e_200",
        "OidbSvcTrpcTcp.0x1277_0",
        "OidbSvcTrpcTcp.0x127a_0",
        "OidbSvcTrpcTcp.0x1289_1",
        "OidbSvcTrpcTcp.0x12a9_200",
        "OidbSvcTrpcTcp.0x12b1_0",
        "OidbSvcTrpcTcp.0x55f_0",
        "OidbSvcTrpcTcp.0x587_74",
        "OidbSvcTrpcTcp.0x5cf_11",
        "OidbSvcTrpcTcp.0x644_1",
        "OidbSvcTrpcTcp.0x6d6_0",
        "OidbSvcTrpcTcp.0x6d6_2",
        "OidbSvcTrpcTcp.0x6d6_3",
        "OidbSvcTrpcTcp.0x6d8_1",
        "OidbSvcTrpcTcp.0x6d9_2",
        "OidbSvcTrpcTcp.0x6d9_4",
        "OidbSvcTrpcTcp.0x758_1",
        "OidbSvcTrpcTcp.0x787_1",
        "OidbSvcTrpcTcp.0x7c1_1",
        "OidbSvcTrpcTcp.0x7c2_5",
        "OidbSvcTrpcTcp.0x88d_0",
        "OidbSvcTrpcTcp.0x88d_111",
        "OidbSvcTrpcTcp.0x88d_14",
        "OidbSvcTrpcTcp.0x899_0",
        "OidbSvcTrpcTcp.0x899_1",
        "OidbSvcTrpcTcp.0x899_9",
        "OidbSvcTrpcTcp.0x89a_0",
        "OidbSvcTrpcTcp.0x89a_15",
        "OidbSvcTrpcTcp.0x8a0_1",
        "OidbSvcTrpcTcp.0x8a1_7",
        "OidbSvcTrpcTcp.0x8f9_14",
        "OidbSvcTrpcTcp.0x8fc_3",
        "OidbSvcTrpcTcp.0x901f_1",
        "OidbSvcTrpcTcp.0x902e_1",
        "OidbSvcTrpcTcp.0x9076_1",
        "OidbSvcTrpcTcp.0x9078_1",
        "OidbSvcTrpcTcp.0x9079_1",
        "OidbSvcTrpcTcp.0x911a_19",
        "OidbSvcTrpcTcp.0x911a_22",
        "OidbSvcTrpcTcp.0x9124_0",
        "OidbSvcTrpcTcp.0x9127_1",
        "OidbSvcTrpcTcp.0x9144_1",
        "OidbSvcTrpcTcp.0x9176_1",
        "OidbSvcTrpcTcp.0x917b_1",
        "OidbSvcTrpcTcp.0x91b6_1",
        "OidbSvcTrpcTcp.0x929b_0",
        "OidbSvcTrpcTcp.0x92d5_0",
        "OidbSvcTrpcTcp.0x92e3_0",
        "OidbSvcTrpcTcp.0x92e4_0",
        "OidbSvcTrpcTcp.0x92eb_0",
        "OidbSvcTrpcTcp.0x930d_0",
        "OidbSvcTrpcTcp.0x930e_0",
        "OidbSvcTrpcTcp.0x93d7_1",
        "OidbSvcTrpcTcp.0x9409_7",
        "OidbSvcTrpcTcp.0x9409_10",
        "OidbSvcTrpcTcp.0x9409_11",
        "OidbSvcTrpcTcp.0x9409_12",
        "OidbSvcTrpcTcp.0x9409_13",
        "OidbSvcTrpcTcp.0x9409_14",
        "OidbSvcTrpcTcp.0x9409_15",
        "OidbSvcTrpcTcp.0x9409_16",
        "OidbSvcTrpcTcp.0x9409_18",
        "OidbSvcTrpcTcp.0x9559_0",
        "OidbSvcTrpcTcp.0x955f_1",
        "OidbSvcTrpcTcp.0x9560_1",
        "OidbSvcTrpcTcp.0x962a_1",
        "OidbSvcTrpcTcp.0x9689_1",
        "OidbSvcTrpcTcp.0x972_6",
        "OidbSvcTrpcTcp.0x9a2_8",
        "OidbSvcTrpcTcp.0x9a2_12",
        "OidbSvcTrpcTcp.0xa80_1",
        "OidbSvcTrpcTcp.0xaf6_0",
        "OidbSvcTrpcTcp.0xb77_57",
        "OidbSvcTrpcTcp.0xcd5",
        "OidbSvcTrpcTcp.0xdc2_34",
        "OidbSvcTrpcTcp.0xe37_700",
        "OidbSvcTrpcTcp.0xe37_800",
        "OidbSvcTrpcTcp.0xe37_1200",
        "OidbSvcTrpcTcp.0xe37_1700",
        "OidbSvcTrpcTcp.0xf55_1",
        "OidbSvcTrpcTcp.0xf57_1",
        "OidbSvcTrpcTcp.0xf57_9",
        "OidbSvcTrpcTcp.0xf57_106",
        "OidbSvcTrpcTcp.0xf59_1",
        "OidbSvcTrpcTcp.0xf59_2",
        "OidbSvcTrpcTcp.0xf5b_1",
        "OidbSvcTrpcTcp.0xf5d_1",
        "OidbSvcTrpcTcp.0xf5d_11",
        "OidbSvcTrpcTcp.0xf65_1",
        "OidbSvcTrpcTcp.0xf65_10",
        "OidbSvcTrpcTcp.0xf67_1",
        "OidbSvcTrpcTcp.0xf67_5",
        "OidbSvcTrpcTcp.0xf6e_1",
        "OidbSvcTrpcTcp.0xf88_1",
        "OidbSvcTrpcTcp.0xf89_1",
        "OidbSvcTrpcTcp.0xfa5_1",
        "OidbSvcTrpcTcp.0xfc9_1",
        "OidbSvcTrpcTcp.0xfd4_1",
        "OidbSvcTrpcTcp.0xfe1",
        "OidbSvcTrpcTcp.0xfe1_2",
        "OidbSvcTrpcTcp.0xfe1_8",
        "OidbSvcTrpcTcp.0xfe4_2",
        "OidbSvcTrpcTcp.0xfe5_2",
        "OidbSvcTrpcTcp.0xfe7_2",
        "OidbSvcTrpcTcp.0xfe7_3",
        "OidbSvcTrpcTcp.0xfe7_4",
        "PbMessageSvc.PbUnReadMsgSeq",
        "ProfileService.GetSimpleInfo",
        "ProfileService.GroupMngReq",
        "ProfileService.Pb.ReqSystemMsgAction.Group",
        "ProfileService.Pb.ReqSystemMsgNew.Group",
        "ProfileService.ReqBatchProcess",
        "ProfileService.SimpleInfo",
        "ProfileService.getGroupInfoReq",
        "PttStore.GroupPttDown",
        "RegPrxySvc.infoLogin",
        "RegPrxySvc.infoSync",
        "StatSvc.GetDevLoginInfo",
        "StatSvc.GetOnlineStatus",
        "StatSvc.SetStatusFromClient",
        "StatSvc.SimpleGet",
        "StatSvc.register",
        "SummaryCard.ReqSummaryCard",
        "VisitorSvc.ReqFavorite",
        "friendlist.AddFriendReq",
        "friendlist.GetFriendListReq",
        "friendlist.GetMultiTroopInfoReq",
        "friendlist.GetTroopListReqV2",
        "friendlist.GetTroopMemberList",
        "friendlist.GetTroopMemberListReq",
        "friendlist.ModifyGroupInfoReq",
        "friendlist.addFriend",
        "friendlist.getFriendGroupList",
        "friendlist.getTroopMemberList",
        "trpc.QQService.CommonLogic.StatusService.SsoGetLikeList",
        "trpc.group.long_msg_interface.MsgService.SsoRecvLongMsg",
        "trpc.group.long_msg_interface.MsgService.SsoSendLongMsg",
        "trpc.login.ecdh.EcdhService.SsoKeyExchange",
        "trpc.login.ecdh.EcdhService.SsoNTLoginAuthCodeLogin",
        "trpc.login.ecdh.EcdhService.SsoNTLoginAuthLogin",
        "trpc.login.ecdh.EcdhService.SsoNTLoginAuthNewDevice",
        "trpc.login.ecdh.EcdhService.SsoNTLoginCheckA1List",
        "trpc.login.ecdh.EcdhService.SsoNTLoginCheckGateWayCode",
        "trpc.login.ecdh.EcdhService.SsoNTLoginCheckSms",
        "trpc.login.ecdh.EcdhService.SsoNTLoginCheckThirdCode",
        "trpc.login.ecdh.EcdhService.SsoNTLoginEasyLogin",
        "trpc.login.ecdh.EcdhService.SsoNTLoginEasyLoginUnusualDevice",
        "trpc.login.ecdh.EcdhService.SsoNTLoginGetSaltList",
        "trpc.login.ecdh.EcdhService.SsoNTLoginGetSms",
        "trpc.login.ecdh.EcdhService.SsoNTLoginOptimusLogin",
        "trpc.login.ecdh.EcdhService.SsoNTLoginPasswordLogin",
        "trpc.login.ecdh.EcdhService.SsoNTLoginPasswordLoginNewDevice",
        "trpc.login.ecdh.EcdhService.SsoNTLoginPasswordLoginUnusualDevice",
        "trpc.login.ecdh.EcdhService.SsoNTLoginRapidLogin",
        "trpc.login.ecdh.EcdhService.SsoNTLoginRefreshA2",
        "trpc.login.ecdh.EcdhService.SsoNTLoginRefreshTicket",
        "trpc.login.ecdh.EcdhService.SsoNTLoginTGTExchangeFastLogin",
        "trpc.login.ecdh.EcdhService.SsoOIDB0x916a",
        "trpc.login.ecdh.EcdhService.SsoOIDB0x916b",
        "trpc.login.ecdh.EcdhService.SsoOIDB0x916c",
        "trpc.login.ecdh.EcdhService.SsoOIDB0x916d",
        "trpc.login.ecdh.EcdhService.SsoQRLoginAuthQr",
        "trpc.login.ecdh.EcdhService.SsoQRLoginCancleQr",
        "trpc.login.ecdh.EcdhService.SsoQRLoginGenQr",
        "trpc.login.ecdh.EcdhService.SsoQRLoginRejectQr",
        "trpc.login.ecdh.EcdhService.SsoQRLoginScanQr",
        "trpc.lplan.like_svr.Like.SsoDoLike",
        "trpc.msg.msg_svc.MsgService.SsoC2CRecallMsg",
        "trpc.msg.msg_svc.MsgService.SsoGetPeerSeq",
        "trpc.msg.msg_svc.MsgService.SsoReadedReport",
        "trpc.msg.olpush.OlPushService.SsoPushAck",
        "trpc.msg.register_proxy.RegisterProxy.PushParams",
        "trpc.msg.register_proxy.RegisterProxy.SsoInfoSync",
        "trpc.o3.ecdh_access.EcdhAccess.SsoEstablishShareKey",
        "trpc.o3.ecdh_access.EcdhAccess.SsoSecureA2Access",
        "trpc.o3.ecdh_access.EcdhAccess.SsoSecureA2Establish",
        "trpc.o3.ecdh_access.EcdhAccess.SsoSecureAccess",
        "trpc.o3.report.Report.SsoReport",
        "trpc.qq_new_tech.status_svc.StatusService.Register",
        "trpc.qq_new_tech.status_svc.StatusService.SetStatus",
        "trpc.qq_new_tech.status_svc.StatusService.SsoHeartBeat",
        "trpc.qq_new_tech.status_svc.StatusService.UnRegister",
        "wtlogin.device_lock",
        "wtlogin.exchange_emp",
        "wtlogin.log_report",
        "wtlogin.login",
        "wtlogin.name2uin",
        "wtlogin.qrlogin",
        "wtlogin.register",
        "wtlogin.trans_emp",
        "wtlogin_device.login",
        "wtlogin_device.tran_sim_emp",
    ])
});
