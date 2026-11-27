use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use dashmap::DashMap;
use serde_json::Value;
use tokio::sync::broadcast;
use xbot_domain::{
    CmdResult, DomainError, DomainEvent, DomainResult, FieldSpec, ForwardNode, FriendProfile,
    GroupMemberProfile, GroupOp, GroupProfile, GroupRole, MessageReceipt, ProtoSpec,
    ProtocolFactory, ProtocolSession, QueryResult, RecallTarget, ReqDecision, SessionCmd,
    SessionQuery, SessionState, SocialOp, StrangerProfile,
};

const MAX_FORWARD_ENTRIES: usize = 1_000;

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub struct SandboxFactory;

impl ProtocolFactory for SandboxFactory {
    fn spec(&self) -> ProtoSpec {
        ProtoSpec {
            id: "sandbox",
            display_name: "Sandbox 本地沙盒协议",
            summary: "内置虚拟好友与测试群，无需外部连接即可联调验证完整 OneBot v11 接口与插件",
            implemented: true,
            badge: "内置就绪",
            fields: vec![FieldSpec {
                key: "defaultGroupId",
                label: "默认测试群号",
                field_type: "number",
                required: false,
                placeholder: "888001",
                default_value: "888001",
                help: "沙盒启动时自动创建的虚拟联调群号",
            }],
        }
    }

    fn create_session(
        &self,
        bot_id: i64,
        nickname: String,
        settings: Value,
    ) -> DomainResult<Arc<dyn ProtocolSession>> {
        let default_group = settings
            .get("defaultGroupId")
            .and_then(|v| {
                v.as_i64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            })
            .filter(|&g| g != 0)
            .unwrap_or(888_001);
        Ok(SandboxSession::new(bot_id, nickname, default_group))
    }
}

pub struct SandboxSession {
    bot_id: i64,
    nickname: RwLock<String>,
    online: AtomicBool,
    connected_at: AtomicI64,
    seq: AtomicU64,
    forward_seq: AtomicU64,
    event_tx: broadcast::Sender<DomainEvent>,
    friends: DashMap<i64, FriendProfile>,
    groups: DashMap<i64, GroupProfile>,
    members: DashMap<(i64, i64), GroupMemberProfile>,
    forwards: DashMap<String, Vec<ForwardNode>>,
}

impl SandboxSession {
    pub fn new(bot_id: i64, nickname: String, default_group: i64) -> Arc<Self> {
        let (event_tx, _) = broadcast::channel(512);
        let sess = Arc::new(Self {
            bot_id,
            nickname: RwLock::new(nickname.clone()),
            online: AtomicBool::new(false),
            connected_at: AtomicI64::new(0),
            seq: AtomicU64::new(1000),
            forward_seq: AtomicU64::new(1),
            event_tx,
            friends: DashMap::new(),
            groups: DashMap::new(),
            members: DashMap::new(),
            forwards: DashMap::new(),
        });
        sess.seed_fixtures(&nickname, default_group);
        sess
    }

    fn ensure_online(&self) -> DomainResult<()> {
        if self.online.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(DomainError::Offline(format!("Sandbox #{}", self.bot_id)))
        }
    }

    fn uptime(&self) -> i64 {
        if !self.online.load(Ordering::SeqCst) {
            return 0;
        }
        let connected_at = self.connected_at.load(Ordering::SeqCst);
        if connected_at == 0 {
            return 0;
        }
        (now_secs() - connected_at).max(0)
    }

    fn seed_fixtures(&self, bot_nick: &str, group_id: i64) {
        for f in [
            FriendProfile {
                user_id: 20001,
                nickname: "Alice".to_string(),
                remark: "Alice (测试好友)".to_string(),
                signature: "DDD + Hexagonal Architecture".to_string(),
                qid: "alice_xbot".to_string(),
                category_id: 0,
                sex: "female".to_string(),
                age: 22,
            },
            FriendProfile {
                user_id: 20002,
                nickname: "Bob".to_string(),
                remark: "Bob".to_string(),
                signature: "OneBot v11 Plugin Developer".to_string(),
                qid: "bob_dev".to_string(),
                category_id: 0,
                sex: "male".to_string(),
                age: 25,
            },
        ] {
            self.friends.insert(f.user_id, f);
        }

        self.groups.insert(
            group_id,
            GroupProfile {
                group_id,
                group_name: "XBot 协议网关联调群".to_string(),
                group_remark: "沙盒测试群".to_string(),
                member_count: 3,
                max_member_count: 500,
                created_time: 1_720_000_000,
                description: "用于本地联调北向 OneBot v11 动作与事件推送".to_string(),
                announcement: "欢迎使用 XBot 多协议网关控制台".to_string(),
                all_shut_up: false,
            },
        );

        for (uid, nick, card, role) in [
            (20001i64, "Alice", "群主·Alice", GroupRole::Owner),
            (20002i64, "Bob", "管理员·Bob", GroupRole::Admin),
            (self.bot_id, bot_nick, bot_nick, GroupRole::Admin),
        ] {
            self.members.insert(
                (group_id, uid),
                GroupMemberProfile {
                    group_id,
                    user_id: uid,
                    nickname: nick.to_string(),
                    card: card.to_string(),
                    special_title: "XBot".to_string(),
                    level: 80,
                    join_time: 1_720_000_100,
                    last_sent_time: 1_730_000_000,
                    shut_up_timestamp: 0,
                    role,
                },
            );
        }
    }

    fn apply_group_op(&self, group_id: i64, op: GroupOp) {
        let now = now_secs();
        match op {
            GroupOp::Kick { user_id, .. } => {
                if self.members.remove(&(group_id, user_id)).is_some() {
                    if let Some(mut g) = self.groups.get_mut(&group_id) {
                        g.member_count = g.member_count.saturating_sub(1);
                    }
                    let _ = self.event_tx.send(DomainEvent::GroupMemberDecrease {
                        group_id,
                        user_id,
                        operator_id: self.bot_id,
                        sub_type: "kick".to_string(),
                        time: now,
                    });
                }
            }
            GroupOp::Ban {
                user_id,
                duration_secs,
            } => {
                if let Some(mut m) = self.members.get_mut(&(group_id, user_id)) {
                    m.shut_up_timestamp = if duration_secs == 0 {
                        0
                    } else {
                        now + duration_secs as i64
                    };
                }
                let _ = self.event_tx.send(DomainEvent::GroupBanChanged {
                    group_id,
                    operator_id: self.bot_id,
                    user_id,
                    duration: duration_secs,
                    time: now,
                });
            }
            GroupOp::WholeBan { enable } => {
                if let Some(mut g) = self.groups.get_mut(&group_id) {
                    g.all_shut_up = enable;
                }
            }
            GroupOp::SetAdmin { user_id, enable } => {
                if let Some(mut m) = self.members.get_mut(&(group_id, user_id)) {
                    m.role = if enable {
                        GroupRole::Admin
                    } else {
                        GroupRole::Member
                    };
                }
                let _ = self.event_tx.send(DomainEvent::GroupAdminChanged {
                    group_id,
                    user_id,
                    is_admin: enable,
                    time: now,
                });
            }
            GroupOp::SetCard { user_id, card } => {
                if let Some(mut m) = self.members.get_mut(&(group_id, user_id)) {
                    m.card = card;
                }
            }
            GroupOp::SetName { name } => {
                if let Some(mut g) = self.groups.get_mut(&group_id) {
                    g.group_name = name;
                }
            }
            GroupOp::SetTitle { user_id, title } => {
                if let Some(mut m) = self.members.get_mut(&(group_id, user_id)) {
                    m.special_title = title;
                }
            }
            GroupOp::Leave => {
                self.members.retain(|&(gid, _), _| gid != group_id);
                self.groups.remove(&group_id);
                let _ = self.event_tx.send(DomainEvent::GroupMemberDecrease {
                    group_id,
                    user_id: self.bot_id,
                    operator_id: self.bot_id,
                    sub_type: "leave".to_string(),
                    time: now,
                });
            }
            GroupOp::React {
                sequence,
                emoji_id,
                is_add,
            } => {
                let _ = self.event_tx.send(DomainEvent::GroupReactionUpdated {
                    group_id,
                    operator_id: self.bot_id,
                    sequence,
                    emoji_id,
                    is_add,
                    time: now,
                });
            }
        }
    }

    fn session_state(&self) -> SessionState {
        let nick = self
            .nickname
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        SessionState {
            protocol: "sandbox",
            bot_id: self.bot_id,
            nickname: nick,
            online: self.online.load(Ordering::SeqCst),
            uptime_secs: self.uptime(),
            avatar_url: None,
        }
    }

    fn change_online(&self, online: bool) -> DomainResult<()> {
        if online {
            self.connected_at.store(now_secs(), Ordering::SeqCst);
            self.online.store(true, Ordering::SeqCst);
            let nick = self.session_state().nickname;
            let _ = self.event_tx.send(DomainEvent::Online {
                bot_id: self.bot_id,
                nickname: nick,
            });
        } else {
            let was_online = self.online.swap(false, Ordering::SeqCst);
            self.connected_at.store(0, Ordering::SeqCst);
            if was_online {
                let _ = self.event_tx.send(DomainEvent::Offline {
                    bot_id: self.bot_id,
                    reason: "manual disconnect".to_string(),
                });
            }
        }
        Ok(())
    }

    fn subscribe_events(&self) -> broadcast::Receiver<DomainEvent> {
        self.event_tx.subscribe()
    }

    fn emit_event(&self, event: DomainEvent) {
        let _ = self.event_tx.send(event);
    }

    fn exec_cmd(&self, cmd: SessionCmd) -> DomainResult<CmdResult> {
        self.ensure_online()?;
        let now = now_secs();
        match cmd {
            SessionCmd::SendMsg {
                group_id, user_id, ..
            } => {
                if group_id.is_none() && user_id.is_none() {
                    return Err(DomainError::InvalidInput {
                        field: "target".to_string(),
                        reason: "either group_id or user_id is required".to_string(),
                    });
                }
                let seq = self.seq.fetch_add(1, Ordering::Relaxed);
                Ok(CmdResult::Receipt(MessageReceipt {
                    sequence: seq,
                    client_sequence: seq,
                    random: rand::random(),
                    timestamp: now,
                }))
            }
            SessionCmd::UploadForward { nodes, .. } => {
                while self.forwards.len() >= MAX_FORWARD_ENTRIES {
                    let Some(evict_key) = self.forwards.iter().next().map(|e| e.key().clone())
                    else {
                        break;
                    };
                    self.forwards.remove(&evict_key);
                }
                let fwd_seq = self.forward_seq.fetch_add(1, Ordering::Relaxed);
                let res_id = format!("sandbox_fwd_{fwd_seq}_{}", rand::random::<u32>());
                self.forwards.insert(res_id.clone(), nodes);
                Ok(CmdResult::ForwardId(res_id))
            }
            SessionCmd::Recall(target) => {
                match target {
                    RecallTarget::Group {
                        group_id,
                        sequence,
                        random,
                    } => {
                        let _ = self.event_tx.send(DomainEvent::GroupMessageRecalled {
                            group_id,
                            operator_id: self.bot_id,
                            author_id: self.bot_id,
                            sequence,
                            random,
                            time: now,
                        });
                    }
                    RecallTarget::Private {
                        user_id,
                        sequence,
                        random,
                        ..
                    } => {
                        let _ = self.event_tx.send(DomainEvent::PrivateMessageRecalled {
                            user_id,
                            sequence,
                            random,
                            time: now,
                        });
                    }
                }
                Ok(CmdResult::Unit)
            }
            SessionCmd::Group { group_id, op } => {
                self.apply_group_op(group_id, op);
                Ok(CmdResult::Unit)
            }
            SessionCmd::Social(SocialOp::Like { .. })
            | SessionCmd::ReviewReq(ReqDecision::Friend { .. } | ReqDecision::Group { .. }) => {
                Ok(CmdResult::Unit)
            }
            SessionCmd::Social(SocialOp::Poke { user_id, group_id }) => {
                let _ = self.event_tx.send(DomainEvent::PokeNotice {
                    group_id,
                    sender_id: self.bot_id,
                    target_id: user_id,
                    action: "戳了戳".to_string(),
                    suffix: String::new(),
                    time: now,
                });
                Ok(CmdResult::Unit)
            }
        }
    }

    fn exec_query(&self, q: SessionQuery) -> DomainResult<QueryResult> {
        match q {
            SessionQuery::Friends { .. } => {
                let mut list: Vec<FriendProfile> =
                    self.friends.iter().map(|e| e.value().clone()).collect();
                list.sort_by_key(|f| f.user_id);
                Ok(QueryResult::Friends(list))
            }
            SessionQuery::Stranger { user_id } => {
                if let Some(f) = self.friends.get(&user_id) {
                    return Ok(QueryResult::Stranger(StrangerProfile {
                        user_id: f.user_id,
                        uid: format!("u_sandbox_{user_id}"),
                        qid: f.qid.clone(),
                        nickname: f.nickname.clone(),
                        remark: f.remark.clone(),
                        signature: f.signature.clone(),
                        sex: f.sex.clone(),
                        age: f.age,
                        level: 64,
                        reg_time: 1_700_000_000,
                    }));
                }
                Ok(QueryResult::Stranger(StrangerProfile {
                    user_id,
                    uid: format!("u_sandbox_{user_id}"),
                    qid: String::new(),
                    nickname: format!("User-{user_id}"),
                    remark: String::new(),
                    signature: String::new(),
                    sex: "unknown".to_string(),
                    age: 0,
                    level: 16,
                    reg_time: 1_710_000_000,
                }))
            }
            SessionQuery::Groups { .. } => {
                let mut list: Vec<GroupProfile> =
                    self.groups.iter().map(|e| e.value().clone()).collect();
                list.sort_by_key(|g| g.group_id);
                Ok(QueryResult::Groups(list))
            }
            SessionQuery::GroupMembers { group_id, .. } => {
                let mut list: Vec<GroupMemberProfile> = self
                    .members
                    .iter()
                    .filter(|e| e.key().0 == group_id)
                    .map(|e| e.value().clone())
                    .collect();
                list.sort_by_key(|m| m.user_id);
                Ok(QueryResult::GroupMembers(list))
            }
            SessionQuery::GroupNotices { .. } => Ok(QueryResult::GroupNotices(Vec::new())),
            SessionQuery::ForwardNodes { res_id } => self
                .forwards
                .get(&res_id)
                .map(|e| QueryResult::ForwardNodes(e.value().clone()))
                .ok_or_else(|| DomainError::NotFound(format!("forward res_id {res_id} not found"))),
            SessionQuery::MediaUrl { .. } => {
                Err(DomainError::UnsupportedOperation("media_url".into()))
            }
            SessionQuery::Credentials => Ok(QueryResult::Credentials(HashMap::new())),
        }
    }
}

#[async_trait]
impl ProtocolSession for SandboxSession {
    fn state(&self) -> SessionState {
        self.session_state()
    }

    async fn set_online(&self, online: bool) -> DomainResult<()> {
        self.change_online(online)
    }

    fn subscribe(&self) -> broadcast::Receiver<DomainEvent> {
        self.subscribe_events()
    }

    fn emit(&self, event: DomainEvent) {
        self.emit_event(event);
    }

    async fn execute(&self, cmd: SessionCmd) -> DomainResult<CmdResult> {
        self.exec_cmd(cmd)
    }

    async fn query(&self, q: SessionQuery) -> DomainResult<QueryResult> {
        self.exec_query(q)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;

    use xbot_domain::{
        CmdResult, DomainError, DomainEvent, ForwardNode, GroupOp, GroupRole, MessageElement,
        ProtocolSession, QueryResult, RecallTarget, ReqDecision, SessionCmd, SessionQuery,
        SocialOp,
    };

    use super::{MAX_FORWARD_ENTRIES, SandboxSession, now_secs};

    #[tokio::test]
    async fn test_sandbox_uptime_tracks_online_and_resets_on_disconnect() {
        let sess = SandboxSession::new(10001, "SandboxBot".to_string(), 888_001);
        assert!(!sess.state().online);
        assert_eq!(sess.state().uptime_secs, 0);

        sess.set_online(true).await.unwrap();
        assert!(sess.state().online);
        sess.connected_at.store(now_secs() - 7, Ordering::SeqCst);
        assert!(sess.state().uptime_secs >= 7);

        sess.set_online(false).await.unwrap();
        assert!(!sess.state().online);
        assert_eq!(sess.connected_at.load(Ordering::SeqCst), 0);
        assert_eq!(sess.state().uptime_secs, 0);
    }

    #[tokio::test]
    async fn test_sandbox_mutating_operations_require_online() {
        let sess = SandboxSession::new(10001, "SandboxBot".to_string(), 888_001);
        let elems = vec![MessageElement::Text {
            text: "hi".to_string(),
        }];
        let nodes = vec![ForwardNode {
            sender_id: 20001,
            sender_name: "Alice".to_string(),
            time: 1_730_000_000,
            elements: elems.clone(),
        }];

        for cmd in [
            SessionCmd::SendMsg {
                group_id: Some(888_001),
                user_id: None,
                elements: elems.clone(),
            },
            SessionCmd::Recall(RecallTarget::Group {
                group_id: 888_001,
                sequence: 1,
                random: 1,
            }),
            SessionCmd::UploadForward {
                group_id: Some(888_001),
                user_id: None,
                nodes,
            },
            SessionCmd::Social(SocialOp::Like {
                user_id: 20001,
                times: 1,
            }),
            SessionCmd::Group {
                group_id: 888_001,
                op: GroupOp::WholeBan { enable: true },
            },
            SessionCmd::ReviewReq(ReqDecision::Friend {
                flag: "f1".into(),
                approve: true,
            }),
        ] {
            assert!(matches!(
                sess.execute(cmd).await,
                Err(DomainError::Offline(_))
            ));
        }

        sess.set_online(true).await.unwrap();
        assert!(
            sess.execute(SessionCmd::SendMsg {
                group_id: Some(888_001),
                user_id: None,
                elements: elems,
            })
            .await
            .is_ok()
        );

        sess.set_online(false).await.unwrap();
        assert!(matches!(
            sess.execute(SessionCmd::Social(SocialOp::Like {
                user_id: 20001,
                times: 1,
            }))
            .await,
            Err(DomainError::Offline(_))
        ));
    }

    #[tokio::test]
    async fn test_sandbox_group_kick_leave_admin_and_ban_events_and_state() {
        let bot_id = 10001;
        let group_id = 888_001;
        let sess = SandboxSession::new(bot_id, "SandboxBot".to_string(), group_id);
        let mut rx = sess.subscribe();

        sess.set_online(true).await.unwrap();
        assert!(matches!(
            rx.recv().await.unwrap(),
            DomainEvent::Online { .. }
        ));

        sess.execute(SessionCmd::Group {
            group_id,
            op: GroupOp::SetAdmin {
                user_id: 20002,
                enable: false,
            },
        })
        .await
        .unwrap();
        let QueryResult::GroupMembers(members) = sess
            .query(SessionQuery::GroupMembers {
                group_id,
                no_cache: false,
            })
            .await
            .unwrap()
        else {
            panic!("expected GroupMembers");
        };
        assert_eq!(
            members.iter().find(|m| m.user_id == 20002).unwrap().role,
            GroupRole::Member
        );
        assert!(matches!(
            rx.recv().await.unwrap(),
            DomainEvent::GroupAdminChanged {
                is_admin: false,
                ..
            }
        ));

        sess.execute(SessionCmd::Group {
            group_id,
            op: GroupOp::Ban {
                user_id: 20002,
                duration_secs: 300,
            },
        })
        .await
        .unwrap();
        assert!(matches!(
            rx.recv().await.unwrap(),
            DomainEvent::GroupBanChanged { duration: 300, .. }
        ));

        sess.execute(SessionCmd::Group {
            group_id,
            op: GroupOp::Kick {
                user_id: 20002,
                reject_add: false,
            },
        })
        .await
        .unwrap();
        assert!(matches!(
            rx.recv().await.unwrap(),
            DomainEvent::GroupMemberDecrease { ref sub_type, .. } if sub_type == "kick"
        ));

        sess.execute(SessionCmd::Group {
            group_id,
            op: GroupOp::Leave,
        })
        .await
        .unwrap();
        let QueryResult::Groups(groups) = sess
            .query(SessionQuery::Groups { no_cache: false })
            .await
            .unwrap()
        else {
            panic!("expected Groups");
        };
        assert!(groups.is_empty());
        assert!(matches!(
            rx.recv().await.unwrap(),
            DomainEvent::GroupMemberDecrease { ref sub_type, .. } if sub_type == "leave"
        ));
    }

    #[tokio::test]
    async fn test_sandbox_forward_messages_cap_and_monotonic_res_id() {
        let sess = SandboxSession::new(10001, "SandboxBot".to_string(), 888_001);
        sess.set_online(true).await.unwrap();

        let nodes = vec![ForwardNode {
            sender_id: 20001,
            sender_name: "Alice".to_string(),
            time: 1_730_000_000,
            elements: vec![MessageElement::Text {
                text: "forward node".to_string(),
            }],
        }];

        let mut ids = HashSet::new();
        let mut last_id = String::new();
        for i in 1..=1_050 {
            let CmdResult::ForwardId(res_id) = sess
                .execute(SessionCmd::UploadForward {
                    group_id: Some(888_001),
                    user_id: None,
                    nodes: nodes.clone(),
                })
                .await
                .unwrap()
            else {
                panic!("expected ForwardId");
            };
            assert!(res_id.starts_with(&format!("sandbox_fwd_{i}_")));
            assert!(ids.insert(res_id.clone()));
            last_id = res_id;
        }

        assert_eq!(sess.forwards.len(), MAX_FORWARD_ENTRIES);
        let QueryResult::ForwardNodes(downloaded) = sess
            .query(SessionQuery::ForwardNodes { res_id: last_id })
            .await
            .unwrap()
        else {
            panic!("expected ForwardNodes");
        };
        assert_eq!(downloaded.len(), 1);
    }
}
