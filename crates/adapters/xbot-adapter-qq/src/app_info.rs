use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Protocols {
    Windows,
    MacOs,
    #[default]
    Linux,
    AndroidPhone,
    AndroidPad,
    AndroidWatch,
}

impl Protocols {
    pub fn parse_sub_protocol(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "windows" | "win" | "win32" => Self::Windows,
            "macos" | "mac" | "darwin" => Self::MacOs,
            "android" | "androidphone" => Self::AndroidPhone,
            "androidpad" => Self::AndroidPad,
            "androidwatch" => Self::AndroidWatch,
            _ => Self::Linux,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Linux => "Linux",
            Self::MacOs => "MacOs",
            Self::Windows => "Windows",
            Self::AndroidPhone => "AndroidPhone",
            Self::AndroidPad => "AndroidPad",
            Self::AndroidWatch => "AndroidWatch",
        }
    }

    pub fn is_pc(self) -> bool {
        matches!(self, Self::Windows | Self::MacOs | Self::Linux)
    }

    pub fn nt_login_platform(self) -> u32 {
        match self {
            Self::Linux => 7,
            Self::MacOs => 5,
            Self::Windows => 4,
            Self::AndroidPhone | Self::AndroidPad | Self::AndroidWatch => 2,
        }
    }

    pub fn long_msg_platform(self) -> u32 {
        match self {
            Self::Linux => 6,
            Self::MacOs => 7,
            Self::Windows => 3,
            Self::AndroidPhone | Self::AndroidPad | Self::AndroidWatch => 9,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WtLoginSdkInfo {
    pub sdk_build_time: u32,
    pub sdk_version: String,
    pub misc_bit_map: u32,
    pub sub_sig_map: u32,
    pub main_sig_map: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BotAppInfo {
    pub os: String,
    pub vendor_os: String,
    pub kernel: String,
    pub qua: String,
    pub current_version: String,
    pub pt_version: String,
    pub sso_version: i32,
    pub package_name: String,
    pub apk_signature_md5: Vec<u8>,
    pub sdk_info: WtLoginSdkInfo,
    pub app_id: i32,
    pub sub_app_id: i32,
    pub app_client_version: u16,
}

pub const MAIN_SIG_MAP_PC: u32 = 169_742_560; // 0x0A1E_10E0

impl BotAppInfo {
    pub fn for_protocol(protocol: Protocols) -> Self {
        match protocol {
            Protocols::Linux => Self::linux(),
            Protocols::MacOs => Self::macos(),
            Protocols::Windows => Self::windows(),
            Protocols::AndroidPhone | Protocols::AndroidPad | Protocols::AndroidWatch => {
                Self::android_phone()
            }
        }
    }

    pub fn linux() -> Self {
        Self {
            os: "Linux".to_string(),
            kernel: "Linux".to_string(),
            vendor_os: "linux".to_string(),
            qua: "V1_LNX_NQ_3.2.35_54395_GW_B".to_string(),
            current_version: "3.2.35-54395".to_string(),
            pt_version: "2.0.0".to_string(),
            sso_version: 19,
            package_name: "com.tencent.qq".to_string(),
            apk_signature_md5: b"com.tencent.qq".to_vec(),
            sdk_info: WtLoginSdkInfo {
                sdk_build_time: 0,
                sdk_version: "nt.wtlogin.0.0.1".to_string(),
                misc_bit_map: 32_764,
                sub_sig_map: 0,
                main_sig_map: MAIN_SIG_MAP_PC,
            },
            app_id: 1_600_001_615,
            sub_app_id: 537_391_511,
            app_client_version: 54_395,
        }
    }

    pub fn macos() -> Self {
        Self {
            os: "Mac".to_string(),
            kernel: "Darwin".to_string(),
            vendor_os: "mac".to_string(),
            qua: String::new(),
            current_version: "6.9.23-20139".to_string(),
            pt_version: "2.0.0".to_string(),
            sso_version: 23,
            package_name: "com.tencent.qq".to_string(),
            apk_signature_md5: b"com.tencent.qq".to_vec(),
            sdk_info: WtLoginSdkInfo {
                sdk_build_time: 0,
                sdk_version: "nt.wtlogin.0.0.1".to_string(),
                misc_bit_map: 12_058_620,
                sub_sig_map: 0,
                main_sig_map: MAIN_SIG_MAP_PC,
            },
            app_id: 1_600_001_602,
            sub_app_id: 537_200_848,
            app_client_version: 13_172,
        }
    }

    pub fn windows() -> Self {
        Self {
            os: "Windows".to_string(),
            kernel: "Windows_NT".to_string(),
            vendor_os: "win32".to_string(),
            qua: String::new(),
            current_version: "9.9.19-35184".to_string(),
            pt_version: "2.0.0".to_string(),
            sso_version: 23,
            package_name: "com.tencent.qq".to_string(),
            apk_signature_md5: b"com.tencent.qq".to_vec(),
            sdk_info: WtLoginSdkInfo {
                sdk_build_time: 0,
                sdk_version: "nt.wtlogin.0.0.1".to_string(),
                misc_bit_map: 12_058_620,
                sub_sig_map: 0,
                main_sig_map: MAIN_SIG_MAP_PC,
            },
            app_id: 1_600_001_604,
            sub_app_id: 537_291_048,
            app_client_version: 35_184,
        }
    }

    pub fn android_phone() -> Self {
        Self {
            os: "Android".to_string(),
            kernel: "Linux".to_string(),
            vendor_os: "android".to_string(),
            qua: "V1_AND_SQ_9.1.60_9160_YYB_D".to_string(),
            current_version: "9.1.60.045f5d19".to_string(),
            pt_version: "9.1.60".to_string(),
            sso_version: 22,
            package_name: "com.tencent.mobileqq".to_string(),
            apk_signature_md5: hex::decode("A6B745BF24A2C277527716F6F36EB68D").unwrap_or_default(),
            sdk_info: WtLoginSdkInfo {
                sdk_build_time: 1_740_483_688,
                sdk_version: "6.0.0.2568".to_string(),
                misc_bit_map: 150_470_524,
                sub_sig_map: 66_560,
                main_sig_map: MAIN_SIG_MAP_PC,
            },
            app_id: 16,
            sub_app_id: 537_275_636,
            app_client_version: 0,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotAppInfoOverride {
    pub os: Option<String>,
    pub vendor_os: Option<String>,
    pub kernel: Option<String>,
    pub qua: Option<String>,
    pub current_version: Option<String>,
    pub pt_version: Option<String>,
    pub sso_version: Option<i32>,
    pub package_name: Option<String>,
    pub wt_login_sdk: Option<String>,
    pub misc_bit_map: Option<u32>,
    pub sub_sig_map: Option<u32>,
    pub main_sig_map: Option<u32>,
    pub app_id: Option<i32>,
    pub sub_app_id: Option<i32>,
    pub app_client_version: Option<u16>,
}

impl BotAppInfoOverride {
    pub fn has_meaningful_fields(&self) -> bool {
        self.current_version.is_some()
            || self.app_client_version.is_some()
            || self.sub_app_id.is_some()
            || self.qua.is_some()
            || self.app_id.is_some()
            || self.pt_version.is_some()
            || self.sso_version.is_some()
    }

    pub fn apply_to(&self, target: &mut BotAppInfo) {
        if let Some(v) = self.os.as_deref().filter(|s| !s.is_empty()) {
            target.os = v.to_string();
        }
        if let Some(v) = self.vendor_os.as_deref().filter(|s| !s.is_empty()) {
            target.vendor_os = v.to_string();
        }
        if let Some(v) = self.kernel.as_deref().filter(|s| !s.is_empty()) {
            target.kernel = v.to_string();
        }
        if let Some(v) = self.qua.as_deref().filter(|s| !s.is_empty()) {
            target.qua = v.to_string();
        }
        if let Some(v) = self.current_version.as_deref().filter(|s| !s.is_empty()) {
            target.current_version = v.to_string();
        }
        if let Some(v) = self.pt_version.as_deref().filter(|s| !s.is_empty()) {
            target.pt_version = v.to_string();
        }
        if let Some(v) = self.sso_version.filter(|&n| n > 0) {
            target.sso_version = v;
        }
        if let Some(v) = self.package_name.as_deref().filter(|s| !s.is_empty()) {
            target.package_name = v.to_string();
        }
        if let Some(v) = self.wt_login_sdk.as_deref().filter(|s| !s.is_empty()) {
            target.sdk_info.sdk_version = v.to_string();
        }
        if let Some(v) = self.misc_bit_map {
            target.sdk_info.misc_bit_map = v;
        }
        if let Some(v) = self.sub_sig_map {
            target.sdk_info.sub_sig_map = v;
        }
        if let Some(v) = self.main_sig_map.filter(|&n| n > 0) {
            target.sdk_info.main_sig_map = v;
        }
        if let Some(v) = self.app_id.filter(|&n| n > 0) {
            target.app_id = v;
        }
        if let Some(v) = self.sub_app_id.filter(|&n| n > 0) {
            target.sub_app_id = v;
        }
        if let Some(v) = self.app_client_version.filter(|&n| n > 0) {
            target.app_client_version = v;
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct BotConfig {
    pub protocol: Protocols,
    pub auto_reconnect: bool,
    pub use_ipv6_network: bool,
    pub get_optimum_server: bool,
    pub highway_chunk_size: usize,
    pub highway_concurrent: usize,
    pub auto_relogin: bool,
    pub sign_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_token: Option<String>,
    pub msf_endpoint_override: Option<String>,
}

impl std::fmt::Debug for BotConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BotConfig")
            .field("protocol", &self.protocol)
            .field("auto_reconnect", &self.auto_reconnect)
            .field("use_ipv6_network", &self.use_ipv6_network)
            .field("get_optimum_server", &self.get_optimum_server)
            .field("highway_chunk_size", &self.highway_chunk_size)
            .field("highway_concurrent", &self.highway_concurrent)
            .field("auto_relogin", &self.auto_relogin)
            .field("sign_url", &self.sign_url)
            .field("sign_token", &"[REDACTED]")
            .field("msf_endpoint_override", &self.msf_endpoint_override)
            .finish()
    }
}

impl Default for BotConfig {
    fn default() -> Self {
        Self {
            protocol: Protocols::Linux,
            auto_reconnect: true,
            use_ipv6_network: false,
            get_optimum_server: true,
            highway_chunk_size: 1024 * 1024,
            highway_concurrent: 4,
            auto_relogin: true,
            sign_url: None,
            sign_token: None,
            msf_endpoint_override: None,
        }
    }
}
