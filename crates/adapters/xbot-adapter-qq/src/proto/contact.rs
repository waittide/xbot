use std::collections::HashMap;

use prost::Message;

#[derive(Clone, PartialEq, Message)]
pub struct IncPullRequest {
    #[prost(uint32, tag = "2")]
    pub req_count: u32,
    #[prost(int64, tag = "3")]
    pub time: i64,
    #[prost(uint32, tag = "4")]
    pub local_seq: u32,
    #[prost(bytes = "vec", optional, tag = "5")]
    pub cookie: Option<Vec<u8>>,
    #[prost(int32, tag = "6")]
    pub flag: i32,
    #[prost(uint32, tag = "7")]
    pub proxy_seq: u32,
    #[prost(message, repeated, tag = "10001")]
    pub request_biz: Vec<IncPullRequestBiz>,
    #[prost(uint32, repeated, tag = "10002")]
    pub ext_sns_flag_key: Vec<u32>,
    #[prost(uint32, repeated, tag = "10003")]
    pub ext_private_id_list_key: Vec<u32>,
}

#[derive(Clone, PartialEq, Message)]
pub struct IncPullRequestBiz {
    #[prost(int32, tag = "1")]
    pub biz_type: i32,
    #[prost(message, optional, tag = "2")]
    pub biz_data: Option<IncPullRequestBizBody>,
}

#[derive(Clone, PartialEq, Message)]
pub struct IncPullRequestBizBody {
    #[prost(int32, repeated, tag = "1")]
    pub keys: Vec<i32>,
}

#[derive(Clone, PartialEq, Message)]
pub struct IncPullResponse {
    #[prost(uint32, tag = "1")]
    pub seq: u32,
    #[prost(bytes = "vec", optional, tag = "2")]
    pub cookie: Option<Vec<u8>>,
    #[prost(bool, tag = "3")]
    pub is_end: bool,
    #[prost(int64, tag = "6")]
    pub time: i64,
    #[prost(int64, tag = "7")]
    pub self_uin: i64,
    #[prost(uint32, tag = "8")]
    pub small_seq: u32,
    #[prost(message, repeated, tag = "101")]
    pub friend_list: Vec<IncPullResponseFriend>,
    #[prost(message, repeated, tag = "102")]
    pub categories: Vec<IncPullResponseCategory>,
}

#[derive(Clone, PartialEq, Message)]
pub struct IncPullResponseFriend {
    #[prost(string, tag = "1")]
    pub uid: String,
    #[prost(int32, tag = "2")]
    pub category_id: i32,
    #[prost(int64, tag = "3")]
    pub uin: i64,
    #[prost(map = "int32, message", tag = "10001")]
    pub sub_biz: HashMap<i32, IncPullResponseSubBiz>,
}

#[derive(Clone, PartialEq, Message)]
pub struct IncPullResponseSubBiz {
    #[prost(map = "int32, int32", tag = "1")]
    pub num_data: HashMap<i32, i32>,
    #[prost(map = "int32, string", tag = "2")]
    pub data: HashMap<i32, String>,
}

#[derive(Clone, PartialEq, Message)]
pub struct IncPullResponseCategory {
    #[prost(int32, tag = "1")]
    pub category_id: i32,
    #[prost(string, tag = "2")]
    pub category_name: String,
    #[prost(int32, tag = "3")]
    pub member_count: i32,
    #[prost(int32, tag = "4")]
    pub sort_id: i32,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupsRequest {
    #[prost(message, optional, tag = "1")]
    pub config: Option<FetchGroupsConfig>,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupsConfig {
    #[prost(message, optional, tag = "1")]
    pub config1: Option<FetchGroupsConfig1>,
    #[prost(message, optional, tag = "2")]
    pub config2: Option<FetchGroupsConfig2>,
    #[prost(message, optional, tag = "3")]
    pub config3: Option<FetchGroupsConfig3>,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupsConfig1 {
    #[prost(bool, tag = "1")]
    pub owner: bool,
    #[prost(bool, tag = "2")]
    pub created_time: bool,
    #[prost(bool, tag = "3")]
    pub member_max: bool,
    #[prost(bool, tag = "4")]
    pub member_count: bool,
    #[prost(bool, tag = "5")]
    pub group_name: bool,
    #[prost(bool, tag = "17")]
    pub shutup_all: bool,
    #[prost(bool, tag = "18")]
    pub description: bool,
    #[prost(bool, tag = "19")]
    pub question: bool,
    #[prost(bool, tag = "30")]
    pub announcement: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupsConfig2 {
    #[prost(bool, tag = "1")]
    pub f1: bool,
    #[prost(bool, tag = "2")]
    pub f2: bool,
    #[prost(bool, tag = "3")]
    pub f3: bool,
    #[prost(bool, tag = "4")]
    pub f4: bool,
    #[prost(bool, tag = "5")]
    pub f5: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupsConfig3 {
    #[prost(bool, tag = "5")]
    pub f5: bool,
    #[prost(bool, tag = "6")]
    pub f6: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupsResponse {
    #[prost(message, repeated, tag = "2")]
    pub groups: Vec<FetchGroupsResponseGroup>,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupsResponseGroup {
    #[prost(int64, tag = "3")]
    pub group_uin: i64,
    #[prost(message, optional, tag = "4")]
    pub info: Option<FetchGroupsResponseGroupInfo>,
    #[prost(message, optional, tag = "5")]
    pub custom_info: Option<FetchGroupsResponseCustomInfo>,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupsResponseGroupInfo {
    #[prost(message, optional, tag = "1")]
    pub group_owner: Option<GroupOwnerId>,
    #[prost(uint32, tag = "2")]
    pub created_time: u32,
    #[prost(uint32, tag = "3")]
    pub member_max: u32,
    #[prost(uint32, tag = "4")]
    pub member_count: u32,
    #[prost(string, tag = "5")]
    pub group_name: String,
    #[prost(uint32, tag = "17")]
    pub shutup_all_timestamp: u32,
    #[prost(string, tag = "18")]
    pub description: String,
    #[prost(string, tag = "19")]
    pub question: String,
    #[prost(string, tag = "30")]
    pub announcement: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct GroupOwnerId {
    #[prost(string, tag = "2")]
    pub uid: String,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupsResponseCustomInfo {
    #[prost(int64, tag = "1")]
    pub last_speak_time: i64,
    #[prost(string, tag = "3")]
    pub remark: String,
    #[prost(uint32, tag = "5")]
    pub latest_seq: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupMembersRequest {
    #[prost(int64, tag = "1")]
    pub group_uin: i64,
    #[prost(uint32, tag = "2")]
    pub field2: u32,
    #[prost(uint32, tag = "3")]
    pub field3: u32,
    #[prost(message, optional, tag = "4")]
    pub body: Option<FetchGroupMembersRequestBody>,
    #[prost(bytes = "vec", optional, tag = "15")]
    pub cookie: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupMembersRequestBody {
    #[prost(bool, tag = "10")]
    pub member_name: bool,
    #[prost(bool, tag = "11")]
    pub member_card: bool,
    #[prost(bool, tag = "12")]
    pub level: bool,
    #[prost(bool, tag = "17")]
    pub special_title: bool,
    #[prost(bool, tag = "100")]
    pub join_timestamp: bool,
    #[prost(bool, tag = "101")]
    pub last_msg_timestamp: bool,
    #[prost(bool, tag = "102")]
    pub shut_up_timestamp: bool,
    #[prost(bool, tag = "107")]
    pub permission: bool,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupMembersResponse {
    #[prost(int64, tag = "1")]
    pub group_uin: i64,
    #[prost(message, repeated, tag = "2")]
    pub members: Vec<FetchGroupMembersResponseMember>,
    #[prost(uint32, tag = "3")]
    pub member_count: u32,
    #[prost(bytes = "vec", optional, tag = "15")]
    pub cookie: Option<Vec<u8>>,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupMembersResponseMember {
    #[prost(message, optional, tag = "1")]
    pub id: Option<FetchGroupMembersResponseId>,
    #[prost(string, tag = "10")]
    pub member_name: String,
    #[prost(message, optional, tag = "11")]
    pub member_card: Option<FetchGroupMembersResponseCard>,
    #[prost(message, optional, tag = "12")]
    pub level: Option<FetchGroupMembersResponseLevel>,
    #[prost(string, optional, tag = "17")]
    pub special_title: Option<String>,
    #[prost(uint32, tag = "100")]
    pub join_timestamp: u32,
    #[prost(uint32, tag = "101")]
    pub last_msg_timestamp: u32,
    #[prost(uint32, tag = "102")]
    pub shut_up_timestamp: u32,
    #[prost(uint32, tag = "107")]
    pub permission: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupMembersResponseId {
    #[prost(string, tag = "2")]
    pub uid: String,
    #[prost(uint32, tag = "4")]
    pub uin: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupMembersResponseCard {
    #[prost(string, optional, tag = "2")]
    pub member_card: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchGroupMembersResponseLevel {
    #[prost(uint32, repeated, tag = "1")]
    pub infos: Vec<u32>,
    #[prost(uint32, tag = "2")]
    pub level: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct StrangerKey {
    #[prost(uint64, tag = "1")]
    pub key: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchStrangerByUinReq {
    #[prost(int64, tag = "1")]
    pub uin: i64,
    #[prost(message, repeated, tag = "3")]
    pub keys: Vec<StrangerKey>,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchStrangerByUidReq {
    #[prost(string, tag = "1")]
    pub uid: String,
    #[prost(message, repeated, tag = "3")]
    pub keys: Vec<StrangerKey>,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchStrangerResponse {
    #[prost(message, optional, tag = "1")]
    pub body: Option<FetchStrangerBody>,
}

#[derive(Clone, PartialEq, Message)]
pub struct FetchStrangerBody {
    #[prost(message, optional, tag = "2")]
    pub properties: Option<StrangerProperties>,
    #[prost(uint32, tag = "3")]
    pub uin: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct StrangerProperties {
    #[prost(message, repeated, tag = "1")]
    pub number_props: Vec<NumberProp>,
    #[prost(message, repeated, tag = "2")]
    pub bytes_props: Vec<BytesProp>,
}

#[derive(Clone, PartialEq, Message)]
pub struct NumberProp {
    #[prost(uint64, tag = "1")]
    pub key: u64,
    #[prost(uint64, tag = "2")]
    pub val: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct BytesProp {
    #[prost(uint64, tag = "1")]
    pub key: u64,
    #[prost(bytes = "vec", tag = "2")]
    pub val: Vec<u8>,
}
