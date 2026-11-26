use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use xbot_domain::{ForwardNode, MessageElement, MessageStorePort, ProtocolSession};

use crate::converter::EventConverter;
use crate::cq::{
    elements_to_segments, parse_message_input, segments_to_cq_string, segments_to_elements,
};
use crate::runtime::DebugWireFrame;
use crate::types::{OneBotError, OneBotSegment};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionParamMeta {
    pub name: &'static str,
    #[serde(rename = "type")]
    pub param_type: &'static str,
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<&'static str>,
    pub desc: &'static str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionMeta {
    pub name: &'static str,
    pub aliases: Vec<&'static str>,
    pub category: &'static str,
    pub summary: &'static str,
    pub read_only: bool,
    pub stream: bool,
    pub returns: &'static str,
    pub params: Vec<ActionParamMeta>,
}

pub struct ActionExecContext {
    pub session: Arc<dyn ProtocolSession>,
    pub store: Arc<dyn MessageStorePort>,
    pub converter: Arc<EventConverter>,
    pub event_broadcaster: tokio::sync::broadcast::Sender<Value>,
    pub debug_tx: tokio::sync::broadcast::Sender<DebugWireFrame>,
}

pub fn opt_uint(params: &Value, key: &str) -> Result<Option<i64>, OneBotError> {
    let Some(v) = params.get(key) else {
        return Ok(None);
    };
    if v.is_null() || v.as_str() == Some("") {
        return Ok(None);
    }
    let n = match v {
        Value::Number(num) => num
            .as_i64()
            .or_else(|| num.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
    .ok_or_else(|| {
        OneBotError::BadParam(key.to_string(), "expected positive integer".to_string())
    })?;

    if n < 1 {
        return Err(OneBotError::BadParam(
            key.to_string(),
            "must be >= 1".to_string(),
        ));
    }
    Ok(Some(n))
}

pub fn req_uint(params: &Value, key: &str) -> Result<i64, OneBotError> {
    opt_uint(params, key)?
        .ok_or_else(|| OneBotError::BadParam(key.to_string(), "missing required uint".to_string()))
}

pub fn opt_int(params: &Value, key: &str) -> Result<Option<i64>, OneBotError> {
    let Some(v) = params.get(key) else {
        return Ok(None);
    };
    if v.is_null() || v.as_str() == Some("") {
        return Ok(None);
    }
    match v {
        Value::Number(num) => num
            .as_i64()
            .or_else(|| num.as_f64().map(|f| f.trunc() as i64))
            .ok_or_else(|| OneBotError::BadParam(key.to_string(), "expected integer".to_string()))
            .map(Some),
        Value::String(s) => s
            .trim()
            .parse::<i64>()
            .map(Some)
            .map_err(|_| OneBotError::BadParam(key.to_string(), "expected integer".to_string())),
        _ => Err(OneBotError::BadParam(
            key.to_string(),
            "expected integer".to_string(),
        )),
    }
}

pub fn req_message_id(params: &Value, key: &str) -> Result<i32, OneBotError> {
    let n = opt_int(params, key)?
        .ok_or_else(|| OneBotError::BadParam(key.to_string(), "missing message_id".to_string()))?;
    if n == 0 || n < i32::MIN as i64 || n > i32::MAX as i64 {
        return Err(OneBotError::BadParam(
            key.to_string(),
            "message_id must be a non-zero signed 32-bit integer".to_string(),
        ));
    }
    Ok(n as i32)
}

pub fn get_bool(params: &Value, key: &str, default: bool) -> Result<bool, OneBotError> {
    let Some(v) = params.get(key) else {
        return Ok(default);
    };
    if v.is_null() {
        return Ok(default);
    }
    match v {
        Value::Bool(b) => Ok(*b),
        Value::Number(n) => Ok(n.as_i64().unwrap_or(0) != 0),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(true),
            "false" | "0" | "no" | "off" => Ok(false),
            _ => Err(OneBotError::BadParam(
                key.to_string(),
                "expected boolean".to_string(),
            )),
        },
        _ => Err(OneBotError::BadParam(
            key.to_string(),
            "expected boolean".to_string(),
        )),
    }
}

pub fn opt_str(params: &Value, key: &str) -> Option<String> {
    let v = params.get(key)?;
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub fn req_str(params: &Value, key: &str) -> Result<String, OneBotError> {
    let s = opt_str(params, key).unwrap_or_default();
    if s.trim().is_empty() {
        return Err(OneBotError::BadParam(
            key.to_string(),
            "missing non-empty string".to_string(),
        ));
    }
    Ok(s)
}

pub fn action_catalog() -> Vec<ActionMeta> {
    let p = |name: &'static str,
             param_type: &'static str,
             required: bool,
             role: Option<&'static str>,
             desc: &'static str| ActionParamMeta {
        name,
        param_type,
        required,
        role,
        desc,
    };

    vec![
        ActionMeta {
            name: "get_login_info",
            aliases: vec![],
            category: "账号与状态",
            summary: "获取当前机器人实例信息",
            read_only: true,
            stream: false,
            returns: "{ user_id: number, nickname: string }",
            params: vec![],
        },
        ActionMeta {
            name: "get_status",
            aliases: vec![],
            category: "账号与状态",
            summary: "获取网关与协议会话运行状态",
            read_only: true,
            stream: false,
            returns: "{ online: boolean, good: boolean, time: number }",
            params: vec![],
        },
        ActionMeta {
            name: "get_version_info",
            aliases: vec![],
            category: "账号与状态",
            summary: "获取 XBot OneBot v11 网关版本",
            read_only: true,
            stream: false,
            returns: "{ app_name: 'xbot', app_version: string, protocol_version: 'v11' }",
            params: vec![],
        },
        ActionMeta {
            name: "can_send_image",
            aliases: vec![],
            category: "账号与状态",
            summary: "检查是否支持发送图片",
            read_only: true,
            stream: false,
            returns: "{ yes: boolean }",
            params: vec![],
        },
        ActionMeta {
            name: "can_send_record",
            aliases: vec![],
            category: "账号与状态",
            summary: "检查是否支持发送语音",
            read_only: true,
            stream: false,
            returns: "{ yes: boolean }",
            params: vec![],
        },
        ActionMeta {
            name: "get_cookies",
            aliases: vec![],
            category: "账号与状态",
            summary: "获取底层平台可选凭据 Cookies",
            read_only: true,
            stream: false,
            returns: "{ cookies: string }",
            params: vec![p("domain", "string", false, None, "目标域名")],
        },
        ActionMeta {
            name: "get_csrf_token",
            aliases: vec![],
            category: "账号与状态",
            summary: "获取底层平台可选 CSRF Token",
            read_only: true,
            stream: false,
            returns: "{ token: number }",
            params: vec![],
        },
        ActionMeta {
            name: "get_credentials",
            aliases: vec![],
            category: "账号与状态",
            summary: "获取平台凭据与 CSRF Token",
            read_only: true,
            stream: false,
            returns: "{ cookies: string, csrf_token: number }",
            params: vec![p("domain", "string", false, None, "目标域名")],
        },
        ActionMeta {
            name: "get_online_clients",
            aliases: vec![],
            category: "账号与状态",
            summary: "获取当前账号在线客户端列表",
            read_only: true,
            stream: false,
            returns: "{ clients: array }",
            params: vec![p("no_cache", "bool", false, None, "是否不使用缓存")],
        },
        ActionMeta {
            name: "clean_cache",
            aliases: vec![],
            category: "账号与状态",
            summary: "清理本地缓存",
            read_only: false,
            stream: false,
            returns: "null",
            params: vec![],
        },
        ActionMeta {
            name: "check_url_safely",
            aliases: vec![],
            category: "账号与状态",
            summary: "检查链接安全性",
            read_only: true,
            stream: false,
            returns: "{ level: number }",
            params: vec![p("url", "string", false, None, "待检查的 URL")],
        },
        ActionMeta {
            name: "send_msg",
            aliases: vec![],
            category: "消息",
            summary: "发送群聊或私聊消息",
            read_only: false,
            stream: false,
            returns: "{ message_id: number }",
            params: vec![
                p("message_type", "string", false, None, "private 或 group"),
                p("user_id", "uint", false, Some("user_id"), "私聊目标用户 ID"),
                p("group_id", "uint", false, Some("group_id"), "目标群组 ID"),
                p(
                    "message",
                    "message",
                    true,
                    None,
                    "消息内容（消息段数组或 CQ 码字符串）",
                ),
                p(
                    "auto_escape",
                    "bool",
                    false,
                    None,
                    "是否纯文本发送，不解析 CQ 码",
                ),
            ],
        },
        ActionMeta {
            name: "send_private_msg",
            aliases: vec![],
            category: "消息",
            summary: "发送私聊消息",
            read_only: false,
            stream: false,
            returns: "{ message_id: number }",
            params: vec![
                p("user_id", "uint", true, Some("user_id"), "目标用户 ID"),
                p("message", "message", true, None, "消息内容"),
                p("auto_escape", "bool", false, None, "是否纯文本发送"),
            ],
        },
        ActionMeta {
            name: "send_group_msg",
            aliases: vec![],
            category: "消息",
            summary: "发送群聊消息",
            read_only: false,
            stream: false,
            returns: "{ message_id: number }",
            params: vec![
                p("group_id", "uint", true, Some("group_id"), "目标群组 ID"),
                p("message", "message", true, None, "消息内容"),
                p("auto_escape", "bool", false, None, "是否纯文本发送"),
            ],
        },
        ActionMeta {
            name: "get_msg",
            aliases: vec![],
            category: "消息",
            summary: "根据 message_id 查询消息详情",
            read_only: true,
            stream: false,
            returns: "MessageEvent",
            params: vec![p(
                "message_id",
                "messageId",
                true,
                Some("message_id"),
                "消息 ID",
            )],
        },
        ActionMeta {
            name: "delete_msg",
            aliases: vec![],
            category: "消息",
            summary: "撤回指定消息",
            read_only: false,
            stream: false,
            returns: "null",
            params: vec![p(
                "message_id",
                "messageId",
                true,
                Some("message_id"),
                "待撤回消息 ID",
            )],
        },
        ActionMeta {
            name: "send_group_forward_msg",
            aliases: vec![],
            category: "消息",
            summary: "发送群合并转发消息",
            read_only: false,
            stream: false,
            returns: "{ message_id: number, res_id: string, forward_id: string }",
            params: vec![
                p("group_id", "uint", true, Some("group_id"), "目标群组 ID"),
                p("messages", "message", true, None, "node 转发节点数组"),
            ],
        },
        ActionMeta {
            name: "send_private_forward_msg",
            aliases: vec![],
            category: "消息",
            summary: "发送私聊合并转发消息",
            read_only: false,
            stream: false,
            returns: "{ message_id: number, res_id: string, forward_id: string }",
            params: vec![
                p("user_id", "uint", true, Some("user_id"), "目标用户 ID"),
                p("messages", "message", true, None, "node 转发节点数组"),
            ],
        },
        ActionMeta {
            name: "send_forward_msg",
            aliases: vec![],
            category: "消息",
            summary: "发送合并转发消息（自动识别群/私聊）",
            read_only: false,
            stream: false,
            returns: "{ message_id: number, res_id: string, forward_id: string }",
            params: vec![
                p("group_id", "uint", false, Some("group_id"), "目标群组 ID"),
                p("user_id", "uint", false, Some("user_id"), "目标用户 ID"),
                p("messages", "message", true, None, "node 转发节点数组"),
            ],
        },
        ActionMeta {
            name: "upload_forward_msg",
            aliases: vec!["upload_foward_msg"],
            category: "消息",
            summary: "上传合并转发消息并获取 res_id",
            read_only: false,
            stream: false,
            returns: "{ res_id: string, forward_id: string, message_id: number }",
            params: vec![
                p("group_id", "uint", false, Some("group_id"), "目标群组 ID"),
                p("user_id", "uint", false, Some("user_id"), "目标用户 ID"),
                p("messages", "message", true, None, "node 转发节点数组"),
            ],
        },
        ActionMeta {
            name: "get_forward_msg",
            aliases: vec![],
            category: "消息",
            summary: "获取合并转发消息内容",
            read_only: true,
            stream: false,
            returns: "{ messages: NodeSegment[] }",
            params: vec![p("id", "string", true, None, "合并转发 res_id 或消息 ID")],
        },
        ActionMeta {
            name: "forward_friend_single_msg",
            aliases: vec![],
            category: "消息",
            summary: "转发单条消息到好友私聊",
            read_only: false,
            stream: false,
            returns: "{ message_id: number }",
            params: vec![
                p("user_id", "uint", true, Some("user_id"), "目标好友 ID"),
                p(
                    "message_id",
                    "messageId",
                    true,
                    Some("message_id"),
                    "待转发消息 ID",
                ),
            ],
        },
        ActionMeta {
            name: "forward_group_single_msg",
            aliases: vec![],
            category: "消息",
            summary: "转发单条消息到群聊",
            read_only: false,
            stream: false,
            returns: "{ message_id: number }",
            params: vec![
                p("group_id", "uint", true, Some("group_id"), "目标群组 ID"),
                p(
                    "message_id",
                    "messageId",
                    true,
                    Some("message_id"),
                    "待转发消息 ID",
                ),
            ],
        },
        ActionMeta {
            name: "get_group_msg_history",
            aliases: vec![],
            category: "消息",
            summary: "获取群聊历史消息记录",
            read_only: true,
            stream: false,
            returns: "{ messages: MessageEvent[] }",
            params: vec![
                p("group_id", "uint", true, Some("group_id"), "目标群组 ID"),
                p("count", "int", false, None, "拉取条数 (默认 20)"),
                p("reverse_order", "bool", false, None, "是否按时间正序返回"),
            ],
        },
        ActionMeta {
            name: "get_friend_msg_history",
            aliases: vec![],
            category: "消息",
            summary: "获取私聊历史消息记录",
            read_only: true,
            stream: false,
            returns: "{ messages: MessageEvent[] }",
            params: vec![
                p("user_id", "uint", true, Some("user_id"), "目标用户 ID"),
                p("count", "int", false, None, "拉取条数 (默认 20)"),
                p("reverse_order", "bool", false, None, "是否按时间正序返回"),
            ],
        },
        ActionMeta {
            name: "mark_msg_as_read",
            aliases: vec![
                "mark_group_msg_as_read",
                "mark_private_msg_as_read",
                "_mark_all_as_read",
            ],
            category: "消息",
            summary: "标记消息已读",
            read_only: false,
            stream: false,
            returns: "null",
            params: vec![
                p(
                    "message_id",
                    "messageId",
                    false,
                    Some("message_id"),
                    "消息 ID",
                ),
                p("group_id", "uint", false, Some("group_id"), "群组 ID"),
                p("user_id", "uint", false, Some("user_id"), "用户 ID"),
            ],
        },
        ActionMeta {
            name: "get_friend_list",
            aliases: vec![],
            category: "好友与互动",
            summary: "获取联系人/好友列表",
            read_only: true,
            stream: false,
            returns: "FriendInfo[]",
            params: vec![p("no_cache", "bool", false, None, "是否强制刷新缓存")],
        },
        ActionMeta {
            name: "get_stranger_info",
            aliases: vec![],
            category: "好友与互动",
            summary: "获取用户资料",
            read_only: true,
            stream: false,
            returns: "StrangerInfo",
            params: vec![
                p("user_id", "uint", true, Some("user_id"), "目标用户 ID"),
                p("no_cache", "bool", false, None, "是否不使用缓存"),
            ],
        },
        ActionMeta {
            name: "send_like",
            aliases: vec![],
            category: "好友与互动",
            summary: "发送资料点赞",
            read_only: false,
            stream: false,
            returns: "null",
            params: vec![
                p("user_id", "uint", true, Some("user_id"), "目标用户 ID"),
                p("times", "int", false, None, "点赞次数 (1-20)"),
            ],
        },
        ActionMeta {
            name: "send_poke",
            aliases: vec!["friend_poke", "group_poke"],
            category: "好友与互动",
            summary: "发送戳一戳互动",
            read_only: false,
            stream: false,
            returns: "null",
            params: vec![
                p("user_id", "uint", true, Some("user_id"), "目标用户 ID"),
                p("group_id", "uint", false, Some("group_id"), "可选群组 ID"),
            ],
        },
        ActionMeta {
            name: "set_msg_emoji_like",
            aliases: vec!["set_group_reaction"],
            category: "好友与互动",
            summary: "设置群消息表情回应",
            read_only: false,
            stream: false,
            returns: "null",
            params: vec![
                p(
                    "message_id",
                    "messageId",
                    true,
                    Some("message_id"),
                    "目标消息 ID",
                ),
                p("emoji_id", "string", true, Some("face_id"), "表情 ID"),
                p("set", "bool", false, None, "true 添加 / false 取消"),
            ],
        },
        ActionMeta {
            name: "get_msg_emoji_likes",
            aliases: vec![],
            category: "好友与互动",
            summary: "查询消息表情回应统计",
            read_only: true,
            stream: false,
            returns: "ReactionSummary[]",
            params: vec![p(
                "message_id",
                "messageId",
                true,
                Some("message_id"),
                "消息 ID",
            )],
        },
        ActionMeta {
            name: "set_friend_add_request",
            aliases: vec![],
            category: "好友与互动",
            summary: "处理好友申请",
            read_only: false,
            stream: false,
            returns: "null",
            params: vec![
                p("flag", "string", true, None, "请求事件 flag"),
                p("approve", "bool", false, None, "是否同意"),
                p("remark", "string", false, None, "好友备注"),
            ],
        },
        ActionMeta {
            name: "get_group_list",
            aliases: vec![],
            category: "群组与管理",
            summary: "获取群组列表",
            read_only: true,
            stream: false,
            returns: "GroupInfo[]",
            params: vec![p("no_cache", "bool", false, None, "是否强制刷新缓存")],
        },
        ActionMeta {
            name: "get_group_info",
            aliases: vec![],
            category: "群组与管理",
            summary: "获取单个群组资料",
            read_only: true,
            stream: false,
            returns: "GroupInfo",
            params: vec![
                p("group_id", "uint", true, Some("group_id"), "群组 ID"),
                p("no_cache", "bool", false, None, "是否强制刷新"),
            ],
        },
        ActionMeta {
            name: "get_group_member_list",
            aliases: vec![],
            category: "群组与管理",
            summary: "获取群成员列表",
            read_only: true,
            stream: false,
            returns: "GroupMemberInfo[]",
            params: vec![
                p("group_id", "uint", true, Some("group_id"), "群组 ID"),
                p("no_cache", "bool", false, None, "是否强制刷新"),
            ],
        },
        ActionMeta {
            name: "get_group_member_info",
            aliases: vec![],
            category: "群组与管理",
            summary: "获取单个群成员信息",
            read_only: true,
            stream: false,
            returns: "GroupMemberInfo",
            params: vec![
                p("group_id", "uint", true, Some("group_id"), "群组 ID"),
                p("user_id", "uint", true, Some("member_id"), "成员 ID"),
                p("no_cache", "bool", false, None, "是否强制刷新"),
            ],
        },
        ActionMeta {
            name: "get_group_honor_info",
            aliases: vec![],
            category: "群组与管理",
            summary: "获取群荣誉信息",
            read_only: true,
            stream: false,
            returns: "{ group_id: number, talkative_list: array, performer_list: array, legend_list: array, strong_newbie_list: array, emotion_list: array }",
            params: vec![
                p("group_id", "uint", true, Some("group_id"), "群组 ID"),
                p("type", "string", false, None, "荣誉类型"),
            ],
        },
        ActionMeta {
            name: "get_group_system_msg",
            aliases: vec![],
            category: "群组与管理",
            summary: "获取群系统通知",
            read_only: true,
            stream: false,
            returns: "{ invited_requests: array, join_requests: array }",
            params: vec![p("count", "int", false, None, "拉取条数 (默认 50)")],
        },
        ActionMeta {
            name: "set_group_kick",
            aliases: vec![],
            category: "群组与管理",
            summary: "移出群成员",
            read_only: false,
            stream: false,
            returns: "null",
            params: vec![
                p("group_id", "uint", true, Some("group_id"), "群组 ID"),
                p("user_id", "uint", true, Some("member_id"), "目标成员 ID"),
                p(
                    "reject_add_request",
                    "bool",
                    false,
                    None,
                    "是否拒绝再次入群",
                ),
            ],
        },
        ActionMeta {
            name: "set_group_ban",
            aliases: vec![],
            category: "群组与管理",
            summary: "群成员单人禁言 / 解除禁言",
            read_only: false,
            stream: false,
            returns: "null",
            params: vec![
                p("group_id", "uint", true, Some("group_id"), "群组 ID"),
                p("user_id", "uint", true, Some("member_id"), "成员 ID"),
                p(
                    "duration",
                    "int",
                    false,
                    Some("duration"),
                    "禁言秒数 (0 解除禁言)",
                ),
            ],
        },
        ActionMeta {
            name: "set_group_whole_ban",
            aliases: vec![],
            category: "群组与管理",
            summary: "设置群全员禁言",
            read_only: false,
            stream: false,
            returns: "null",
            params: vec![
                p("group_id", "uint", true, Some("group_id"), "群组 ID"),
                p("enable", "bool", false, None, "是否开启全员禁言"),
            ],
        },
        ActionMeta {
            name: "set_group_admin",
            aliases: vec![],
            category: "群组与管理",
            summary: "设置或取消群管理员",
            read_only: false,
            stream: false,
            returns: "null",
            params: vec![
                p("group_id", "uint", true, Some("group_id"), "群组 ID"),
                p("user_id", "uint", true, Some("member_id"), "成员 ID"),
                p("enable", "bool", false, None, "true 设置 / false 取消"),
            ],
        },
        ActionMeta {
            name: "set_group_card",
            aliases: vec![],
            category: "群组与管理",
            summary: "设置群成员名片",
            read_only: false,
            stream: false,
            returns: "null",
            params: vec![
                p("group_id", "uint", true, Some("group_id"), "群组 ID"),
                p("user_id", "uint", true, Some("member_id"), "成员 ID"),
                p("card", "string", false, None, "新群名片"),
            ],
        },
        ActionMeta {
            name: "set_group_name",
            aliases: vec![],
            category: "群组与管理",
            summary: "修改群名称",
            read_only: false,
            stream: false,
            returns: "null",
            params: vec![
                p("group_id", "uint", true, Some("group_id"), "群组 ID"),
                p("group_name", "string", true, None, "新群名称"),
            ],
        },
        ActionMeta {
            name: "set_group_special_title",
            aliases: vec![],
            category: "群组与管理",
            summary: "设置群成员专属头衔",
            read_only: false,
            stream: false,
            returns: "null",
            params: vec![
                p("group_id", "uint", true, Some("group_id"), "群组 ID"),
                p("user_id", "uint", true, Some("member_id"), "成员 ID"),
                p("special_title", "string", false, None, "专属头衔"),
            ],
        },
        ActionMeta {
            name: "set_group_leave",
            aliases: vec![],
            category: "群组与管理",
            summary: "退出群聊",
            read_only: false,
            stream: false,
            returns: "null",
            params: vec![p("group_id", "uint", true, Some("group_id"), "群组 ID")],
        },
        ActionMeta {
            name: "set_group_add_request",
            aliases: vec![],
            category: "群组与管理",
            summary: "处理加群请求或邀请",
            read_only: false,
            stream: false,
            returns: "null",
            params: vec![
                p("flag", "string", true, None, "请求事件 flag"),
                p("sub_type", "string", false, None, "add 或 invite"),
                p("approve", "bool", false, None, "是否同意"),
                p("reason", "string", false, None, "拒绝理由"),
            ],
        },
        ActionMeta {
            name: "get_image",
            aliases: vec![],
            category: "媒体与文件",
            summary: "获取图片文件及下载链接",
            read_only: true,
            stream: false,
            returns: "{ file: string, url: string, file_size: string, file_name: string }",
            params: vec![p("file", "string", true, Some("file_id"), "图片文件名")],
        },
        ActionMeta {
            name: "get_record",
            aliases: vec![],
            category: "媒体与文件",
            summary: "获取语音文件信息",
            read_only: true,
            stream: false,
            returns: "{ file: string, url: string, file_size: string, file_name: string }",
            params: vec![
                p("file", "string", true, Some("file_id"), "语音文件标识"),
                p("out_format", "string", false, None, "输出格式"),
            ],
        },
        ActionMeta {
            name: "get_file",
            aliases: vec![],
            category: "媒体与文件",
            summary: "获取文件元数据与链接",
            read_only: true,
            stream: false,
            returns: "{ file: string, url: string, file_size: string, file_name: string }",
            params: vec![p("file_id", "string", true, Some("file_id"), "文件 ID")],
        },
    ]
}

pub async fn dispatch_action(
    ctx: &ActionExecContext,
    raw_action: &str,
    params: &Value,
) -> Result<Value, OneBotError> {
    let normalized = if raw_action == ".handle_quick_operation"
        || raw_action == ".handle_quick_operation_async"
    {
        ".handle_quick_operation"
    } else {
        raw_action.trim_start_matches('.')
    };

    match normalized {
        ".handle_quick_operation" => {
            let context_ev = params.get("context").cloned().unwrap_or(Value::Null);
            let op = params.get("operation").cloned().unwrap_or(Value::Null);
            execute_quick_operation(ctx, &context_ev, &op).await?;
            Ok(Value::Null)
        }
        "get_login_info" => {
            let user_id = ctx.session.bot_id();
            let nickname = ctx.session.nickname().await;
            Ok(json!({ "user_id": user_id, "nickname": nickname }))
        }
        "get_status" => {
            let online = ctx.session.is_online();
            Ok(json!({
                "online": online,
                "good": online,
                "time": ctx.session.uptime_secs(),
            }))
        }
        "get_version_info" => Ok(json!({
            "app_name": "xbot",
            "app_version": env!("CARGO_PKG_VERSION"),
            "protocol_version": "v11",
        })),
        "can_send_image" | "can_send_record" => Ok(json!({ "yes": true })),
        "get_cookies" => {
            let creds = ctx.session.get_platform_credentials().await?;
            let cookies = creds.get("cookies").cloned().unwrap_or_default();
            Ok(json!({ "cookies": cookies }))
        }
        "get_csrf_token" => {
            let creds = ctx.session.get_platform_credentials().await?;
            let token: i32 = creds
                .get("csrf_token")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            Ok(json!({ "token": token }))
        }
        "get_credentials" => {
            let creds = ctx.session.get_platform_credentials().await?;
            let cookies = creds.get("cookies").cloned().unwrap_or_default();
            let token: i32 = creds
                .get("csrf_token")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            Ok(json!({ "cookies": cookies, "csrf_token": token }))
        }
        "get_online_clients" => Ok(json!({ "clients": [] })),
        "clean_cache" => Ok(Value::Null),
        "check_url_safely" => Ok(json!({ "level": 1 })),

        "send_msg" => {
            let msg_type = opt_str(params, "message_type").unwrap_or_default();
            let group_id = opt_uint(params, "group_id")?;
            let user_id = opt_uint(params, "user_id")?;
            let is_group = if msg_type == "group" {
                true
            } else if msg_type == "private" {
                false
            } else {
                group_id.is_some()
            };
            let msg_val = params.get("message").ok_or_else(|| {
                OneBotError::BadParam("message".to_string(), "missing message".to_string())
            })?;
            let auto_escape = get_bool(params, "auto_escape", false)?;
            let segs = parse_message_input(msg_val, auto_escape)?;
            if !segs.is_empty() && segs.iter().all(|s| s.seg_type == "node") {
                return send_forward_helper(
                    ctx,
                    if is_group { group_id } else { None },
                    user_id,
                    &segs,
                )
                .await;
            }
            send_segments_helper(
                ctx,
                if is_group {
                    Some(req_uint(params, "group_id")?)
                } else {
                    None
                },
                if is_group {
                    None
                } else {
                    Some(req_uint(params, "user_id")?)
                },
                &segs,
            )
            .await
        }
        "send_private_msg" => {
            let user_id = req_uint(params, "user_id")?;
            let msg_val = params.get("message").ok_or_else(|| {
                OneBotError::BadParam("message".to_string(), "missing message".to_string())
            })?;
            let auto_escape = get_bool(params, "auto_escape", false)?;
            let segs = parse_message_input(msg_val, auto_escape)?;
            send_segments_helper(ctx, None, Some(user_id), &segs).await
        }
        "send_group_msg" => {
            let group_id = req_uint(params, "group_id")?;
            let msg_val = params.get("message").ok_or_else(|| {
                OneBotError::BadParam("message".to_string(), "missing message".to_string())
            })?;
            let auto_escape = get_bool(params, "auto_escape", false)?;
            let segs = parse_message_input(msg_val, auto_escape)?;
            send_segments_helper(ctx, Some(group_id), None, &segs).await
        }
        "get_msg" => {
            let message_id = req_message_id(params, "message_id")?;
            let row = ctx.store.get_message(message_id)?.ok_or_else(|| {
                OneBotError::ActionFailed(format!("message {message_id} not found"))
            })?;
            let mut out = row.event_json;
            out["real_id"] = json!(row.sequence);
            Ok(out)
        }
        "delete_msg" => {
            let message_id = req_message_id(params, "message_id")?;
            delete_msg_helper(ctx, message_id).await?;
            Ok(Value::Null)
        }
        "send_group_forward_msg" => {
            let group_id = req_uint(params, "group_id")?;
            let raw = params
                .get("messages")
                .or_else(|| params.get("message"))
                .ok_or_else(|| {
                    OneBotError::BadParam("messages".to_string(), "required".to_string())
                })?;
            let segs = parse_message_input(raw, false)?;
            send_forward_helper(ctx, Some(group_id), None, &segs).await
        }
        "send_private_forward_msg" => {
            let user_id = req_uint(params, "user_id")?;
            let raw = params
                .get("messages")
                .or_else(|| params.get("message"))
                .ok_or_else(|| {
                    OneBotError::BadParam("messages".to_string(), "required".to_string())
                })?;
            let segs = parse_message_input(raw, false)?;
            send_forward_helper(ctx, None, Some(user_id), &segs).await
        }
        "send_forward_msg" => {
            let group_id = opt_uint(params, "group_id")?;
            let user_id = opt_uint(params, "user_id")?;
            if group_id.is_none() && user_id.is_none() {
                return Err(OneBotError::BadParam(
                    "group_id/user_id".to_string(),
                    "either group_id or user_id is required".to_string(),
                ));
            }
            let raw = params
                .get("messages")
                .or_else(|| params.get("message"))
                .ok_or_else(|| {
                    OneBotError::BadParam("messages".to_string(), "required".to_string())
                })?;
            let segs = parse_message_input(raw, false)?;
            send_forward_helper(ctx, group_id, user_id, &segs).await
        }
        "upload_forward_msg" | "upload_foward_msg" => {
            let group_id = opt_uint(params, "group_id")?;
            let user_id = opt_uint(params, "user_id")?;
            let raw = params
                .get("messages")
                .or_else(|| params.get("message"))
                .ok_or_else(|| {
                    OneBotError::BadParam("messages".to_string(), "required".to_string())
                })?;
            let segs = parse_message_input(raw, false)?;
            let nodes = parse_forward_nodes(ctx, &segs).await?;
            let res_id = ctx
                .session
                .upload_forward_messages(group_id, user_id, &nodes)
                .await?;
            Ok(json!({
                "res_id": res_id,
                "forward_id": res_id,
                "message_id": 0,
            }))
        }
        "get_forward_msg" => {
            let raw_id = opt_str(params, "id")
                .or_else(|| opt_str(params, "message_id"))
                .ok_or_else(|| OneBotError::BadParam("id".to_string(), "missing id".to_string()))?;

            let mut session_hint: Option<(bool, i64)> = None;
            let res_id = if let Ok(mid) = raw_id.parse::<i32>()
                && let Some(stored) = ctx.store.get_message(mid)?
            {
                session_hint = Some((stored.is_group, stored.session_id));
                if let Some(found) = stored.elements.iter().find_map(|el| match el {
                    MessageElement::Forward { res_id } => Some(res_id.clone()),
                    _ => None,
                }) {
                    found
                } else {
                    raw_id
                }
            } else {
                if let Ok(Some(gid)) = opt_uint(params, "group_id") {
                    session_hint = Some((true, gid));
                } else if let Ok(Some(uid)) = opt_uint(params, "user_id") {
                    session_hint = Some((false, uid));
                }
                raw_id
            };

            let known_groups: Vec<i64> = if session_hint.is_none() {
                ctx.session
                    .fetch_groups(false)
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .map(|g| g.group_id)
                    .collect()
            } else {
                Vec::new()
            };

            let nodes = ctx.session.download_forward_messages(&res_id).await?;
            let formatted: Vec<Value> = nodes
                .into_iter()
                .map(|n| {
                    let segs = elements_to_segments(&n.elements, |orig_seq| {
                        if let Some((is_group, session_id)) = session_hint
                            && let Some(m) = ctx
                                .store
                                .find_by_sequence(is_group, session_id, orig_seq)
                                .ok()
                                .flatten()
                        {
                            return Some(m.message_id);
                        }
                        if let Some(m) = ctx
                            .store
                            .find_by_sequence(false, n.sender_id, orig_seq)
                            .ok()
                            .flatten()
                        {
                            return Some(m.message_id);
                        }
                        known_groups.iter().find_map(|&gid| {
                            ctx.store
                                .find_by_sequence(true, gid, orig_seq)
                                .ok()
                                .flatten()
                                .map(|m| m.message_id)
                        })
                    });
                    let raw_msg = segments_to_cq_string(&segs);
                    json!({
                        "type": "node",
                        "data": {
                            "user_id": n.sender_id,
                            "nickname": n.sender_name,
                            "time": n.time,
                            "message": segs,
                            "content": segs,
                            "raw_message": raw_msg,
                        }
                    })
                })
                .collect();
            Ok(json!({ "messages": formatted }))
        }
        "forward_friend_single_msg" => {
            let user_id = req_uint(params, "user_id")?;
            let mid = req_message_id(params, "message_id")?;
            let row = ctx
                .store
                .get_message(mid)?
                .ok_or_else(|| OneBotError::ActionFailed(format!("message {mid} not found")))?;
            let segs = elements_to_segments(&row.elements, |orig_seq| {
                ctx.store
                    .find_by_sequence(row.is_group, row.session_id, orig_seq)
                    .ok()
                    .flatten()
                    .map(|m| m.message_id)
            });
            send_segments_helper(ctx, None, Some(user_id), &segs).await
        }
        "forward_group_single_msg" => {
            let group_id = req_uint(params, "group_id")?;
            let mid = req_message_id(params, "message_id")?;
            let row = ctx
                .store
                .get_message(mid)?
                .ok_or_else(|| OneBotError::ActionFailed(format!("message {mid} not found")))?;
            let segs = elements_to_segments(&row.elements, |orig_seq| {
                ctx.store
                    .find_by_sequence(row.is_group, row.session_id, orig_seq)
                    .ok()
                    .flatten()
                    .map(|m| m.message_id)
            });
            send_segments_helper(ctx, Some(group_id), None, &segs).await
        }
        "get_group_msg_history" => {
            let group_id = req_uint(params, "group_id")?;
            let count = opt_int(params, "count")?.unwrap_or(20).clamp(1, 200) as usize;
            let reverse_order = get_bool(params, "reverse_order", true)?;
            let messages = ctx
                .store
                .query_history(true, group_id, count, reverse_order)?;
            Ok(json!({ "messages": messages }))
        }
        "get_friend_msg_history" => {
            let user_id = req_uint(params, "user_id")?;
            let count = opt_int(params, "count")?.unwrap_or(20).clamp(1, 200) as usize;
            let reverse_order = get_bool(params, "reverse_order", true)?;
            let messages = ctx
                .store
                .query_history(false, user_id, count, reverse_order)?;
            Ok(json!({ "messages": messages }))
        }
        "mark_msg_as_read"
        | "mark_group_msg_as_read"
        | "mark_private_msg_as_read"
        | "_mark_all_as_read" => Ok(Value::Null),

        "get_friend_list" => {
            let no_cache = get_bool(params, "no_cache", false)?;
            let list = ctx.session.fetch_friends(no_cache).await?;
            let items: Vec<Value> = list
                .into_iter()
                .map(|f| {
                    json!({
                        "user_id": f.user_id,
                        "nickname": f.nickname,
                        "remark": f.remark,
                        "sex": f.sex,
                        "age": f.age,
                        "qid": f.qid,
                        "category_id": f.category_id,
                    })
                })
                .collect();
            Ok(Value::Array(items))
        }
        "get_stranger_info" => {
            let user_id = req_uint(params, "user_id")?;
            let p = ctx.session.fetch_stranger_info(user_id).await?;
            Ok(json!({
                "user_id": p.user_id,
                "uid": p.uid,
                "qid": p.qid,
                "nickname": p.nickname,
                "remark": p.remark,
                "sex": p.sex,
                "age": p.age,
                "long_nick": p.signature,
                "level": p.level,
                "qq_level": p.level,
                "reg_time": p.reg_time,
            }))
        }
        "send_like" => {
            let user_id = req_uint(params, "user_id")?;
            let times = opt_int(params, "times")?.unwrap_or(1).clamp(1, 20) as u32;
            ctx.session.send_like(user_id, times).await?;
            Ok(Value::Null)
        }
        "send_poke" | "friend_poke" | "group_poke" => {
            let user_id = opt_uint(params, "user_id")?
                .or(opt_uint(params, "target_id")?)
                .ok_or_else(|| {
                    OneBotError::BadParam("user_id".to_string(), "required".to_string())
                })?;
            let group_id = if normalized == "friend_poke" {
                None
            } else if normalized == "group_poke" {
                Some(req_uint(params, "group_id")?)
            } else {
                opt_uint(params, "group_id")?
            };
            ctx.session.send_poke(user_id, group_id).await?;
            Ok(Value::Null)
        }
        "set_msg_emoji_like" | "set_group_reaction" => {
            let mid = req_message_id(params, "message_id")?;
            let code = opt_str(params, "emoji_id")
                .or_else(|| opt_str(params, "code"))
                .ok_or_else(|| {
                    OneBotError::BadParam("emoji_id".to_string(), "missing emoji_id".to_string())
                })?;
            let is_add = if params.get("is_set").is_some() {
                get_bool(params, "is_set", true)?
            } else {
                get_bool(params, "set", true)?
            };
            let row = ctx
                .store
                .get_message(mid)?
                .ok_or_else(|| OneBotError::ActionFailed(format!("message {mid} not found")))?;
            if !row.is_group {
                return Err(OneBotError::BadParam(
                    "message_id".to_string(),
                    "emoji reaction requires a group message".to_string(),
                ));
            }
            ctx.session
                .set_group_reaction(row.session_id, row.sequence, &code, is_add)
                .await?;
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64;
            let self_id = ctx.session.bot_id();
            let _ = ctx.store.update_reaction(
                row.session_id,
                row.sequence,
                &code,
                self_id,
                is_add,
                now,
            );
            Ok(Value::Null)
        }
        "get_msg_emoji_likes" => {
            let mid = req_message_id(params, "message_id")?;
            let row = ctx
                .store
                .get_message(mid)?
                .ok_or_else(|| OneBotError::ActionFailed(format!("message {mid} not found")))?;
            if !row.is_group {
                return Err(OneBotError::BadParam(
                    "message_id".to_string(),
                    "emoji reaction requires a group message".to_string(),
                ));
            }
            let list = ctx.store.get_reactions(row.session_id, row.sequence)?;
            let items: Vec<Value> = list
                .into_iter()
                .map(|r| {
                    let users: Vec<Value> = r
                        .users
                        .into_iter()
                        .map(|u| json!({ "user_id": u }))
                        .collect();
                    json!({
                        "emoji_id": r.emoji_id,
                        "emoji_type": r.emoji_type.to_string(),
                        "count": r.count,
                        "last_reaction_time": r.last_reaction_time,
                        "users": users,
                    })
                })
                .collect();
            Ok(Value::Array(items))
        }
        "set_friend_add_request" => {
            let flag = req_str(params, "flag")?;
            let approve = get_bool(params, "approve", true)?;
            ctx.session.handle_friend_request(&flag, approve).await?;
            Ok(Value::Null)
        }

        "get_group_list" => {
            let no_cache = get_bool(params, "no_cache", false)?;
            let list = ctx.session.fetch_groups(no_cache).await?;
            let items: Vec<Value> = list
                .into_iter()
                .map(|g| {
                    json!({
                        "group_id": g.group_id,
                        "group_name": g.group_name,
                        "group_remark": g.group_remark,
                        "member_count": g.member_count,
                        "max_member_count": g.max_member_count,
                        "group_create_time": g.created_time,
                        "group_memo": g.announcement,
                        "group_description": g.description,
                        "group_all_shut": if g.all_shut_up { -1 } else { 0 },
                    })
                })
                .collect();
            Ok(Value::Array(items))
        }
        "get_group_info" => {
            let group_id = req_uint(params, "group_id")?;
            let no_cache = get_bool(params, "no_cache", false)?;
            let list = ctx.session.fetch_groups(no_cache).await?;
            let g = list
                .into_iter()
                .find(|i| i.group_id == group_id)
                .ok_or_else(|| OneBotError::ActionFailed(format!("group {group_id} not found")))?;
            Ok(json!({
                "group_id": g.group_id,
                "group_name": g.group_name,
                "group_remark": g.group_remark,
                "member_count": g.member_count,
                "max_member_count": g.max_member_count,
                "group_create_time": g.created_time,
                "group_level": 0,
                "group_memo": g.announcement,
                "group_description": g.description,
                "group_all_shut": if g.all_shut_up { -1 } else { 0 },
            }))
        }
        "get_group_member_list" => {
            let group_id = req_uint(params, "group_id")?;
            let no_cache = get_bool(params, "no_cache", false)?;
            let members = ctx.session.fetch_group_members(group_id, no_cache).await?;
            let items: Vec<Value> = members
                .into_iter()
                .map(|m| {
                    json!({
                        "group_id": m.group_id,
                        "user_id": m.user_id,
                        "nickname": m.nickname,
                        "card": m.card,
                        "sex": "unknown",
                        "age": 0,
                        "area": "",
                        "join_time": m.join_time,
                        "last_sent_time": m.last_sent_time,
                        "level": m.level.to_string(),
                        "role": m.role.as_str(),
                        "unfriendly": false,
                        "title": m.special_title,
                        "title_expire_time": 0,
                        "card_changeable": true,
                        "shut_up_timestamp": m.shut_up_timestamp,
                    })
                })
                .collect();
            Ok(Value::Array(items))
        }
        "get_group_member_info" => {
            let group_id = req_uint(params, "group_id")?;
            let user_id = req_uint(params, "user_id")?;
            let no_cache = get_bool(params, "no_cache", false)?;
            let members = ctx.session.fetch_group_members(group_id, no_cache).await?;
            let m = members
                .into_iter()
                .find(|i| i.user_id == user_id)
                .ok_or_else(|| {
                    OneBotError::ActionFailed(format!(
                        "member {user_id} not found in group {group_id}"
                    ))
                })?;
            Ok(json!({
                "group_id": m.group_id,
                "user_id": m.user_id,
                "nickname": m.nickname,
                "card": m.card,
                "sex": "unknown",
                "age": 0,
                "area": "",
                "join_time": m.join_time,
                "last_sent_time": m.last_sent_time,
                "level": m.level.to_string(),
                "role": m.role.as_str(),
                "unfriendly": false,
                "title": m.special_title,
                "title_expire_time": 0,
                "card_changeable": true,
                "shut_up_timestamp": m.shut_up_timestamp,
            }))
        }
        "get_group_honor_info" => {
            let group_id = req_uint(params, "group_id")?;
            Ok(json!({
                "group_id": group_id,
                "talkative_list": [],
                "performer_list": [],
                "legend_list": [],
                "strong_newbie_list": [],
                "emotion_list": [],
            }))
        }
        "get_group_system_msg" => {
            let count = opt_int(params, "count")?.unwrap_or(50).clamp(1, 100) as u64;
            let notifs = ctx.session.get_group_notifications(count).await?;
            let mut invited = Vec::new();
            let mut join_reqs = Vec::new();
            for n in notifs {
                let entry = json!({
                    "request_id": n.seq,
                    "group_id": n.group_id,
                    "invitor_uin": n.inviter_id,
                    "requester_uin": n.target_id,
                    "message": n.comment,
                    "checked": n.state != 1,
                    "actor": 0,
                    "flag": n.flag,
                });
                if n.notif_type == 22 {
                    invited.push(entry);
                } else {
                    join_reqs.push(entry);
                }
            }
            Ok(json!({
                "invited_requests": invited,
                "join_requests": join_reqs,
            }))
        }
        "set_group_kick" => {
            let group_id = req_uint(params, "group_id")?;
            let user_id = req_uint(params, "user_id")?;
            let reject = get_bool(params, "reject_add_request", false)?;
            ctx.session
                .set_group_kick(group_id, user_id, reject)
                .await?;
            Ok(Value::Null)
        }
        "set_group_ban" => {
            let group_id = req_uint(params, "group_id")?;
            let user_id = req_uint(params, "user_id")?;
            let duration = opt_int(params, "duration")?.unwrap_or(1800).max(0) as u32;
            ctx.session
                .set_group_ban(group_id, user_id, duration)
                .await?;
            Ok(Value::Null)
        }
        "set_group_whole_ban" => {
            let group_id = req_uint(params, "group_id")?;
            let enable = get_bool(params, "enable", true)?;
            ctx.session.set_group_whole_ban(group_id, enable).await?;
            Ok(Value::Null)
        }
        "set_group_admin" => {
            let group_id = req_uint(params, "group_id")?;
            let user_id = req_uint(params, "user_id")?;
            let enable = get_bool(params, "enable", true)?;
            ctx.session
                .set_group_admin(group_id, user_id, enable)
                .await?;
            Ok(Value::Null)
        }
        "set_group_card" => {
            let group_id = req_uint(params, "group_id")?;
            let user_id = req_uint(params, "user_id")?;
            let card = opt_str(params, "card").unwrap_or_default();
            ctx.session.set_group_card(group_id, user_id, &card).await?;
            Ok(Value::Null)
        }
        "set_group_name" => {
            let group_id = req_uint(params, "group_id")?;
            let group_name = req_str(params, "group_name")?;
            ctx.session.set_group_name(group_id, &group_name).await?;
            Ok(Value::Null)
        }
        "set_group_special_title" => {
            let group_id = req_uint(params, "group_id")?;
            let user_id = req_uint(params, "user_id")?;
            let title = opt_str(params, "special_title").unwrap_or_default();
            ctx.session
                .set_group_special_title(group_id, user_id, &title)
                .await?;
            Ok(Value::Null)
        }
        "set_group_leave" => {
            let group_id = req_uint(params, "group_id")?;
            ctx.session.set_group_leave(group_id).await?;
            Ok(Value::Null)
        }
        "set_group_anonymous" | "set_group_anonymous_ban" => Ok(Value::Null),
        "set_group_add_request" => {
            let flag = req_str(params, "flag")?;
            let sub_type = opt_str(params, "sub_type").or_else(|| opt_str(params, "type"));
            let approve = get_bool(params, "approve", true)?;
            let reason = opt_str(params, "reason").unwrap_or_default();
            ctx.session
                .handle_group_request(&flag, sub_type.as_deref(), approve, &reason)
                .await?;
            Ok(Value::Null)
        }

        "get_image" | "get_record" | "get_file" => {
            let mtype = match normalized {
                "get_image" => "image",
                "get_record" => "record",
                _ => "file",
            };
            let key = opt_str(params, "file")
                .or_else(|| opt_str(params, "file_id"))
                .ok_or_else(|| {
                    OneBotError::BadParam("file".to_string(), "missing file key".to_string())
                })?;

            if let Some(rec) = ctx.store.get_media(mtype, &key)? {
                let fresh_url = if !rec.file_uuid.is_empty() {
                    ctx.session
                        .resolve_media_url(&rec.file_uuid)
                        .await
                        .unwrap_or(rec.url)
                } else {
                    rec.url
                };
                return Ok(json!({
                    "file": rec.local_path,
                    "url": fresh_url,
                    "file_size": rec.file_size.to_string(),
                    "file_name": rec.file_name,
                }));
            }
            Ok(json!({
                "file": key,
                "url": "",
                "file_size": "0",
                "file_name": key,
            }))
        }
        "get_rkey" | "nc_get_rkey" => Ok(json!([])),

        other => Err(OneBotError::UnknownAction(other.to_string())),
    }
}

async fn send_segments_helper(
    ctx: &ActionExecContext,
    group_id: Option<i64>,
    user_id: Option<i64>,
    segs: &[OneBotSegment],
) -> Result<Value, OneBotError> {
    let elements = segments_to_elements(segs, |mid| {
        ctx.store
            .get_message(mid)
            .ok()
            .flatten()
            .map(|r| (r.sequence, r.sender_id, r.timestamp))
    })?;
    if elements.is_empty() {
        return Err(OneBotError::BadParam(
            "message".to_string(),
            "message cannot be empty".to_string(),
        ));
    }

    let receipt = ctx
        .session
        .send_message(group_id, user_id, &elements)
        .await?;

    let self_id = ctx.session.bot_id();
    let self_nick = ctx.session.nickname().await;
    let (message_id, sent_event) = ctx.converter.record_outbound_message(
        self_id,
        &self_nick,
        group_id,
        user_id,
        receipt.sequence,
        receipt.client_sequence,
        receipt.random,
        receipt.timestamp,
        &elements,
    );
    let _ = ctx.debug_tx.send(DebugWireFrame::Event {
        bot_id: self_id.to_string(),
        event: sent_event.clone(),
    });
    let _ = ctx.event_broadcaster.send(sent_event);

    Ok(json!({ "message_id": message_id }))
}

async fn parse_forward_nodes(
    ctx: &ActionExecContext,
    segs: &[OneBotSegment],
) -> Result<Vec<ForwardNode>, OneBotError> {
    let self_id = ctx.session.bot_id();
    let self_nick = ctx.session.nickname().await;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;

    let mut nodes = Vec::with_capacity(segs.len());
    for seg in segs {
        if seg.seg_type != "node" {
            return Err(OneBotError::BadParam(
                "messages".to_string(),
                "forward message array must contain only `node` segments".to_string(),
            ));
        }
        if let Some(ref_id) = seg
            .get_string_lossy("id")
            .or_else(|| seg.get_string_lossy("message_id"))
            && let Ok(mid) = ref_id.parse::<i32>()
            && let Some(row) = ctx.store.get_message(mid)?
        {
            nodes.push(ForwardNode {
                sender_id: row.sender_id,
                sender_name: row.sender.nickname,
                time: row.timestamp,
                elements: row.elements,
            });
            continue;
        }

        let sender_id = seg
            .get_string_lossy("user_id")
            .or_else(|| seg.get_string_lossy("uin"))
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(self_id);
        let sender_name = seg
            .get_string_lossy("nickname")
            .or_else(|| seg.get_string_lossy("name"))
            .unwrap_or_else(|| self_nick.clone());
        let time = seg
            .get_string_lossy("time")
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(now);

        let content_val = seg
            .data
            .get("content")
            .or_else(|| seg.data.get("message"))
            .ok_or_else(|| {
                OneBotError::BadParam("node.content".to_string(), "missing content".to_string())
            })?;
        let child_segs = parse_message_input(content_val, false)?;
        let elements = segments_to_elements(&child_segs, |mid| {
            ctx.store
                .get_message(mid)
                .ok()
                .flatten()
                .map(|r| (r.sequence, r.sender_id, r.timestamp))
        })?;

        nodes.push(ForwardNode {
            sender_id,
            sender_name,
            time,
            elements,
        });
    }
    Ok(nodes)
}

async fn send_forward_helper(
    ctx: &ActionExecContext,
    group_id: Option<i64>,
    user_id: Option<i64>,
    segs: &[OneBotSegment],
) -> Result<Value, OneBotError> {
    let nodes = parse_forward_nodes(ctx, segs).await?;
    let res_id = ctx
        .session
        .upload_forward_messages(group_id, user_id, &nodes)
        .await?;

    let forward_seg = OneBotSegment::new("forward", [("id", Value::String(res_id.clone()))]);
    let sent = send_segments_helper(ctx, group_id, user_id, &[forward_seg]).await?;
    let message_id = sent.get("message_id").and_then(|v| v.as_i64()).unwrap_or(0);
    Ok(json!({
        "message_id": message_id,
        "res_id": res_id,
        "forward_id": res_id,
    }))
}

async fn delete_msg_helper(ctx: &ActionExecContext, message_id: i32) -> Result<(), OneBotError> {
    let row = ctx
        .store
        .get_message(message_id)?
        .ok_or_else(|| OneBotError::ActionFailed(format!("message {message_id} not found")))?;
    if row.is_group {
        ctx.session
            .recall_group_message(row.session_id, row.sequence, row.random)
            .await?;
    } else {
        ctx.session
            .recall_private_message(
                row.session_id,
                row.sequence,
                row.client_sequence,
                row.random,
                row.timestamp,
            )
            .await?;
    }
    Ok(())
}

pub async fn execute_quick_operation(
    ctx: &ActionExecContext,
    event: &Value,
    operation: &Value,
) -> Result<(), OneBotError> {
    if !operation.is_object() {
        return Ok(());
    }
    let post_type = event
        .get("post_type")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    match post_type {
        "message" => {
            let msg_type = event
                .get("message_type")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let is_group = msg_type == "group";
            let group_id = event.get("group_id").and_then(|v| v.as_i64());
            let user_id = event.get("user_id").and_then(|v| v.as_i64());
            let message_id = event.get("message_id").and_then(|v| v.as_i64());

            if let Some(reply_val) = operation.get("reply")
                && !reply_val.is_null()
            {
                let auto_escape = get_bool(operation, "auto_escape", false)?;
                let mut segs = parse_message_input(reply_val, auto_escape)?;
                if is_group
                    && get_bool(operation, "at_sender", true)?
                    && let Some(uid) = user_id
                {
                    segs.insert(0, OneBotSegment::text(" "));
                    segs.insert(0, OneBotSegment::at(uid.to_string()));
                }
                let _ = send_segments_helper(
                    ctx,
                    if is_group { group_id } else { None },
                    if is_group { None } else { user_id },
                    &segs,
                )
                .await;
            }

            if get_bool(operation, "delete", false)?
                && let Some(mid) = message_id
                && mid != 0
                && let Ok(mid32) = i32::try_from(mid)
            {
                let _ = delete_msg_helper(ctx, mid32).await;
            }

            if is_group && let (Some(gid), Some(uid)) = (group_id, user_id) {
                if get_bool(operation, "kick", false)? {
                    let _ = ctx.session.set_group_kick(gid, uid, false).await;
                }
                if get_bool(operation, "ban", false)? {
                    let dur = opt_int(operation, "ban_duration")?.unwrap_or(1800).max(1) as u32;
                    let _ = ctx.session.set_group_ban(gid, uid, dur).await;
                }
            }
        }
        "request" => {
            let req_type = event
                .get("request_type")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let Some(flag) = event.get("flag").and_then(|v| v.as_str()) else {
                return Ok(());
            };
            if operation.get("approve").is_none() {
                return Ok(());
            }
            let approve = get_bool(operation, "approve", true)?;
            if req_type == "friend" {
                let _ = ctx.session.handle_friend_request(flag, approve).await;
            } else if req_type == "group" {
                let sub = event.get("sub_type").and_then(|v| v.as_str());
                let reason = opt_str(operation, "reason").unwrap_or_default();
                let _ = ctx
                    .session
                    .handle_group_request(flag, sub, approve, &reason)
                    .await;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use tokio::sync::broadcast;
    use xbot_adapter_sandbox::SandboxSession;
    use xbot_infra::SqliteMessageStore;

    fn make_test_ctx() -> ActionExecContext {
        let session: Arc<dyn ProtocolSession> =
            SandboxSession::new(100_861_001, "XBot-Test".to_string(), 888_001);
        let store: Arc<dyn MessageStorePort> =
            Arc::new(SqliteMessageStore::open_in_memory().unwrap());
        let converter = Arc::new(EventConverter::new(Arc::clone(&store)));
        let (event_broadcaster, _) = broadcast::channel(64);
        let (debug_tx, _) = broadcast::channel(64);
        ActionExecContext {
            session,
            store,
            converter,
            event_broadcaster,
            debug_tx,
        }
    }

    #[tokio::test]
    async fn test_action_catalog_completeness_and_dispatch() {
        let catalog = action_catalog();
        let names: HashSet<&str> = catalog.iter().map(|a| a.name).collect();
        assert_eq!(
            names.len(),
            catalog.len(),
            "duplicate action names in catalog"
        );

        for required in [
            "upload_forward_msg",
            "forward_friend_single_msg",
            "forward_group_single_msg",
            "get_group_honor_info",
            "get_online_clients",
            "clean_cache",
            "check_url_safely",
        ] {
            assert!(
                names.contains(required),
                "missing `{required}` in action_catalog()"
            );
        }

        let ctx = make_test_ctx();
        ctx.session.connect().await.unwrap();

        for meta in &catalog {
            let res = dispatch_action(&ctx, meta.name, &json!({})).await;
            assert!(
                !matches!(res, Err(OneBotError::UnknownAction(_))),
                "catalog action `{}` returned UnknownAction",
                meta.name
            );
            for alias in &meta.aliases {
                let alias_res = dispatch_action(&ctx, alias, &json!({})).await;
                assert!(
                    !matches!(alias_res, Err(OneBotError::UnknownAction(_))),
                    "catalog alias `{alias}` returned UnknownAction"
                );
            }
        }
    }

    #[tokio::test]
    async fn test_private_emoji_likes_rejected_and_forward_reply_lookup() {
        let ctx = make_test_ctx();
        ctx.session.connect().await.unwrap();

        let priv_sent = dispatch_action(
            &ctx,
            "send_private_msg",
            &json!({ "user_id": 20001, "message": "private hello" }),
        )
        .await
        .unwrap();
        let priv_mid = priv_sent["message_id"].as_i64().unwrap();

        let emoji_err = dispatch_action(
            &ctx,
            "get_msg_emoji_likes",
            &json!({ "message_id": priv_mid }),
        )
        .await
        .unwrap_err();
        assert!(matches!(emoji_err, OneBotError::BadParam(ref f, _) if f == "message_id"));

        let m1_sent = dispatch_action(
            &ctx,
            "send_group_msg",
            &json!({ "group_id": 888_001, "message": "root group msg" }),
        )
        .await
        .unwrap();
        let m1_id = m1_sent["message_id"].as_i64().unwrap() as i32;

        let m2_sent = dispatch_action(
            &ctx,
            "send_group_msg",
            &json!({
                "group_id": 888_001,
                "message": format!("[CQ:reply,id={m1_id}]replying to root")
            }),
        )
        .await
        .unwrap();
        let m2_id = m2_sent["message_id"].as_i64().unwrap() as i32;

        let fwd_single = dispatch_action(
            &ctx,
            "forward_group_single_msg",
            &json!({ "group_id": 888_001, "message_id": m2_id }),
        )
        .await
        .unwrap();
        let fwd_single_id = fwd_single["message_id"].as_i64().unwrap() as i32;
        let fwd_single_row = ctx.store.get_message(fwd_single_id).unwrap().unwrap();
        let orig_m1_row = ctx.store.get_message(m1_id).unwrap().unwrap();
        assert!(fwd_single_row.elements.iter().any(|el| matches!(
            el,
            MessageElement::Reply { sequence, .. } if *sequence == orig_m1_row.sequence
        )));

        let fwd_multi = dispatch_action(
            &ctx,
            "send_group_forward_msg",
            &json!({
                "group_id": 888_001,
                "messages": [{ "type": "node", "data": { "id": m2_id.to_string() } }]
            }),
        )
        .await
        .unwrap();
        let res_id = fwd_multi["res_id"].as_str().unwrap().to_string();

        let fetched = dispatch_action(&ctx, "get_forward_msg", &json!({ "id": res_id }))
            .await
            .unwrap();
        let reply_seg_id = fetched["messages"][0]["data"]["message"][0]["data"]["id"]
            .as_str()
            .unwrap();
        assert_eq!(reply_seg_id, m1_id.to_string());
    }
}
