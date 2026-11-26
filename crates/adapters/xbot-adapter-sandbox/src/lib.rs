use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_FORWARD_ENTRIES: usize = 1_000;

use async_trait::async_trait;
use dashmap::DashMap;
use serde_json::Value;
use tokio::sync::{RwLock, broadcast};
use xbot_domain::{
    DomainError, DomainEvent, DomainResult, ForwardNode, FriendProfile, GroupMemberProfile,
    GroupProfile, GroupRole, MessageElement, MessageReceipt, ProtocolDescriptor, ProtocolFactory,
    ProtocolFieldSpec, ProtocolSession, StrangerProfile,
};

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub struct SandboxProtocolFactory;

impl ProtocolFactory for SandboxProtocolFactory {
    fn descriptor(&self) -> ProtocolDescriptor {
        ProtocolDescriptor {
            id: "sandbox",
            display_name: "Sandbox 本地沙盒协议",
            summary: "内置虚拟好友与测试群，无需外部连接即可联调验证完整 OneBot v11 接口与插件",
            implemented: true,
            badge: "内置就绪",
            fields: vec![ProtocolFieldSpec {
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
            .filter(|&g| g > 0)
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
        sess.seed_defaults(&nickname, default_group);
        sess
    }

    fn ensure_online(&self) -> DomainResult<()> {
        if !self.is_online() {
            return Err(DomainError::Offline(format!(
                "bot {} is offline",
                self.bot_id
            )));
        }
        Ok(())
    }

    fn seed_defaults(&self, bot_nick: &str, group_id: i64) {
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
}

#[async_trait]
impl ProtocolSession for SandboxSession {
    fn protocol_id(&self) -> &str {
        "sandbox"
    }

    fn bot_id(&self) -> i64 {
        self.bot_id
    }

    async fn nickname(&self) -> String {
        self.nickname.read().await.clone()
    }

    fn is_online(&self) -> bool {
        self.online.load(Ordering::SeqCst)
    }

    fn uptime_secs(&self) -> i64 {
        if !self.is_online() {
            return 0;
        }
        let connected_at = self.connected_at.load(Ordering::SeqCst);
        if connected_at == 0 {
            return 0;
        }
        (now_secs() - connected_at).max(0)
    }

    async fn connect(&self) -> DomainResult<()> {
        self.connected_at.store(now_secs(), Ordering::SeqCst);
        self.online.store(true, Ordering::SeqCst);
        let nick = self.nickname().await;
        let _ = self.event_tx.send(DomainEvent::Online {
            bot_id: self.bot_id,
            nickname: nick,
        });
        Ok(())
    }

    async fn disconnect(&self) -> DomainResult<()> {
        let was_online = self.online.swap(false, Ordering::SeqCst);
        self.connected_at.store(0, Ordering::SeqCst);
        if was_online {
            let _ = self.event_tx.send(DomainEvent::Offline {
                bot_id: self.bot_id,
                reason: "manual disconnect".to_string(),
            });
        }
        Ok(())
    }

    fn subscribe_events(&self) -> broadcast::Receiver<DomainEvent> {
        self.event_tx.subscribe()
    }

    fn inject_event(&self, event: DomainEvent) {
        let _ = self.event_tx.send(event);
    }

    async fn send_message(
        &self,
        group_id: Option<i64>,
        user_id: Option<i64>,
        _elements: &[MessageElement],
    ) -> DomainResult<MessageReceipt> {
        self.ensure_online()?;
        if group_id.is_none() && user_id.is_none() {
            return Err(DomainError::InvalidInput {
                field: "target".to_string(),
                reason: "either group_id or user_id is required".to_string(),
            });
        }
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        Ok(MessageReceipt {
            sequence: seq,
            client_sequence: seq,
            random: rand::random(),
            timestamp: now_secs(),
        })
    }

    async fn recall_group_message(
        &self,
        group_id: i64,
        sequence: u64,
        random: u32,
    ) -> DomainResult<()> {
        self.ensure_online()?;
        let _ = self.event_tx.send(DomainEvent::GroupMessageRecalled {
            group_id,
            operator_id: self.bot_id,
            author_id: self.bot_id,
            sequence,
            random,
            time: now_secs(),
        });
        Ok(())
    }

    async fn recall_private_message(
        &self,
        user_id: i64,
        sequence: u64,
        _client_sequence: u64,
        random: u32,
        _timestamp: i64,
    ) -> DomainResult<()> {
        self.ensure_online()?;
        let _ = self.event_tx.send(DomainEvent::PrivateMessageRecalled {
            user_id,
            sequence,
            random,
            time: now_secs(),
        });
        Ok(())
    }

    async fn upload_forward_messages(
        &self,
        _group_id: Option<i64>,
        _user_id: Option<i64>,
        nodes: &[ForwardNode],
    ) -> DomainResult<String> {
        self.ensure_online()?;
        while self.forwards.len() >= MAX_FORWARD_ENTRIES {
            let Some(evict_key) = self.forwards.iter().next().map(|e| e.key().clone()) else {
                break;
            };
            self.forwards.remove(&evict_key);
        }
        let fwd_seq = self.forward_seq.fetch_add(1, Ordering::Relaxed);
        let res_id = format!("sandbox_fwd_{fwd_seq}_{}", rand::random::<u32>());
        self.forwards.insert(res_id.clone(), nodes.to_vec());
        Ok(res_id)
    }

    async fn download_forward_messages(&self, res_id: &str) -> DomainResult<Vec<ForwardNode>> {
        self.forwards
            .get(res_id)
            .map(|e| e.value().clone())
            .ok_or_else(|| DomainError::NotFound(format!("forward res_id {res_id} not found")))
    }

    async fn fetch_friends(&self, _no_cache: bool) -> DomainResult<Vec<FriendProfile>> {
        let mut list: Vec<FriendProfile> = self.friends.iter().map(|e| e.value().clone()).collect();
        list.sort_by_key(|f| f.user_id);
        Ok(list)
    }

    async fn fetch_stranger_info(&self, user_id: i64) -> DomainResult<StrangerProfile> {
        if let Some(f) = self.friends.get(&user_id) {
            return Ok(StrangerProfile {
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
            });
        }
        Ok(StrangerProfile {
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
        })
    }

    async fn fetch_groups(&self, _no_cache: bool) -> DomainResult<Vec<GroupProfile>> {
        let mut list: Vec<GroupProfile> = self.groups.iter().map(|e| e.value().clone()).collect();
        list.sort_by_key(|g| g.group_id);
        Ok(list)
    }

    async fn fetch_group_members(
        &self,
        group_id: i64,
        _no_cache: bool,
    ) -> DomainResult<Vec<GroupMemberProfile>> {
        let mut list: Vec<GroupMemberProfile> = self
            .members
            .iter()
            .filter(|e| e.key().0 == group_id)
            .map(|e| e.value().clone())
            .collect();
        list.sort_by_key(|m| m.user_id);
        Ok(list)
    }

    async fn send_like(&self, _user_id: i64, _times: u32) -> DomainResult<()> {
        self.ensure_online()?;
        Ok(())
    }

    async fn send_poke(&self, user_id: i64, group_id: Option<i64>) -> DomainResult<()> {
        self.ensure_online()?;
        let _ = self.event_tx.send(DomainEvent::PokeNotice {
            group_id,
            sender_id: self.bot_id,
            target_id: user_id,
            action: "戳了戳".to_string(),
            suffix: String::new(),
            time: now_secs(),
        });
        Ok(())
    }

    async fn set_group_reaction(
        &self,
        group_id: i64,
        sequence: u64,
        emoji_id: &str,
        is_add: bool,
    ) -> DomainResult<()> {
        self.ensure_online()?;
        let _ = self.event_tx.send(DomainEvent::GroupReactionUpdated {
            group_id,
            operator_id: self.bot_id,
            sequence,
            emoji_id: emoji_id.to_string(),
            is_add,
            time: now_secs(),
        });
        Ok(())
    }

    async fn set_group_kick(
        &self,
        group_id: i64,
        user_id: i64,
        _reject_add_request: bool,
    ) -> DomainResult<()> {
        self.ensure_online()?;
        if self.members.remove(&(group_id, user_id)).is_some() {
            if let Some(mut g) = self.groups.get_mut(&group_id) {
                g.member_count = g.member_count.saturating_sub(1);
            }
            let _ = self.event_tx.send(DomainEvent::GroupMemberDecrease {
                group_id,
                user_id,
                operator_id: self.bot_id,
                sub_type: "kick".to_string(),
                time: now_secs(),
            });
        }
        Ok(())
    }

    async fn set_group_ban(
        &self,
        group_id: i64,
        user_id: i64,
        duration_secs: u32,
    ) -> DomainResult<()> {
        self.ensure_online()?;
        let now = now_secs();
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
        Ok(())
    }

    async fn set_group_whole_ban(&self, group_id: i64, enable: bool) -> DomainResult<()> {
        self.ensure_online()?;
        if let Some(mut g) = self.groups.get_mut(&group_id) {
            g.all_shut_up = enable;
        }
        Ok(())
    }

    async fn set_group_admin(&self, group_id: i64, user_id: i64, enable: bool) -> DomainResult<()> {
        self.ensure_online()?;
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
            time: now_secs(),
        });
        Ok(())
    }

    async fn set_group_card(&self, group_id: i64, user_id: i64, card: &str) -> DomainResult<()> {
        self.ensure_online()?;
        if let Some(mut m) = self.members.get_mut(&(group_id, user_id)) {
            m.card = card.to_string();
        }
        Ok(())
    }

    async fn set_group_name(&self, group_id: i64, group_name: &str) -> DomainResult<()> {
        self.ensure_online()?;
        if let Some(mut g) = self.groups.get_mut(&group_id) {
            g.group_name = group_name.to_string();
        }
        Ok(())
    }

    async fn set_group_special_title(
        &self,
        group_id: i64,
        user_id: i64,
        title: &str,
    ) -> DomainResult<()> {
        self.ensure_online()?;
        if let Some(mut m) = self.members.get_mut(&(group_id, user_id)) {
            m.special_title = title.to_string();
        }
        Ok(())
    }

    async fn set_group_leave(&self, group_id: i64) -> DomainResult<()> {
        self.ensure_online()?;
        self.members.retain(|&(gid, _), _| gid != group_id);
        self.groups.remove(&group_id);
        let _ = self.event_tx.send(DomainEvent::GroupMemberDecrease {
            group_id,
            user_id: self.bot_id,
            operator_id: self.bot_id,
            sub_type: "leave".to_string(),
            time: now_secs(),
        });
        Ok(())
    }

    async fn handle_friend_request(&self, _flag: &str, _approve: bool) -> DomainResult<()> {
        self.ensure_online()?;
        Ok(())
    }

    async fn handle_group_request(
        &self,
        _flag: &str,
        _sub_type: Option<&str>,
        _approve: bool,
        _reason: &str,
    ) -> DomainResult<()> {
        self.ensure_online()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;

    use xbot_domain::{
        DomainError, DomainEvent, ForwardNode, GroupRole, MessageElement, ProtocolSession,
    };

    use super::{MAX_FORWARD_ENTRIES, SandboxSession, now_secs};

    #[tokio::test]
    async fn test_sandbox_uptime_tracks_online_and_resets_on_disconnect() {
        let sess = SandboxSession::new(10001, "SandboxBot".to_string(), 888_001);
        assert!(!sess.is_online());
        assert_eq!(sess.uptime_secs(), 0);

        sess.connect().await.unwrap();
        assert!(sess.is_online());
        sess.connected_at.store(now_secs() - 7, Ordering::SeqCst);
        assert!(sess.uptime_secs() >= 7);

        sess.disconnect().await.unwrap();
        assert!(!sess.is_online());
        assert_eq!(sess.connected_at.load(Ordering::SeqCst), 0);
        assert_eq!(sess.uptime_secs(), 0);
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

        assert!(matches!(
            sess.send_message(Some(888_001), None, &elems).await,
            Err(DomainError::Offline(_))
        ));
        assert!(matches!(
            sess.recall_group_message(888_001, 1, 1).await,
            Err(DomainError::Offline(_))
        ));
        assert!(matches!(
            sess.recall_private_message(20001, 1, 1, 1, 1_730_000_000)
                .await,
            Err(DomainError::Offline(_))
        ));
        assert!(matches!(
            sess.upload_forward_messages(Some(888_001), None, &nodes)
                .await,
            Err(DomainError::Offline(_))
        ));
        assert!(matches!(
            sess.send_like(20001, 1).await,
            Err(DomainError::Offline(_))
        ));
        assert!(matches!(
            sess.send_poke(20001, Some(888_001)).await,
            Err(DomainError::Offline(_))
        ));
        assert!(matches!(
            sess.set_group_reaction(888_001, 1, "128077", true).await,
            Err(DomainError::Offline(_))
        ));
        assert!(matches!(
            sess.set_group_kick(888_001, 20002, false).await,
            Err(DomainError::Offline(_))
        ));
        assert!(matches!(
            sess.set_group_ban(888_001, 20002, 60).await,
            Err(DomainError::Offline(_))
        ));
        assert!(matches!(
            sess.set_group_whole_ban(888_001, true).await,
            Err(DomainError::Offline(_))
        ));
        assert!(matches!(
            sess.set_group_admin(888_001, 20002, false).await,
            Err(DomainError::Offline(_))
        ));
        assert!(matches!(
            sess.set_group_card(888_001, 20002, "card").await,
            Err(DomainError::Offline(_))
        ));
        assert!(matches!(
            sess.set_group_name(888_001, "new_name").await,
            Err(DomainError::Offline(_))
        ));
        assert!(matches!(
            sess.set_group_special_title(888_001, 20002, "title").await,
            Err(DomainError::Offline(_))
        ));
        assert!(matches!(
            sess.set_group_leave(888_001).await,
            Err(DomainError::Offline(_))
        ));
        assert!(matches!(
            sess.handle_friend_request("flag1", true).await,
            Err(DomainError::Offline(_))
        ));
        assert!(matches!(
            sess.handle_group_request("flag2", Some("add"), true, "")
                .await,
            Err(DomainError::Offline(_))
        ));

        sess.connect().await.unwrap();
        assert!(sess.send_message(Some(888_001), None, &elems).await.is_ok());

        sess.disconnect().await.unwrap();
        assert!(matches!(
            sess.send_like(20001, 1).await,
            Err(DomainError::Offline(_))
        ));
    }

    #[tokio::test]
    async fn test_sandbox_group_kick_leave_admin_and_ban_events_and_state() {
        let bot_id = 10001;
        let group_id = 888_001;
        let sess = SandboxSession::new(bot_id, "SandboxBot".to_string(), group_id);
        let mut rx = sess.subscribe_events();

        sess.connect().await.unwrap();
        assert!(matches!(
            rx.recv().await.unwrap(),
            DomainEvent::Online { .. }
        ));

        // 1. Admin toggle emits GroupAdminChanged and updates member role
        sess.set_group_admin(group_id, 20002, false).await.unwrap();
        let members = sess.fetch_group_members(group_id, false).await.unwrap();
        let bob = members.iter().find(|m| m.user_id == 20002).unwrap();
        assert_eq!(bob.role, GroupRole::Member);
        match rx.recv().await.unwrap() {
            DomainEvent::GroupAdminChanged {
                group_id: gid,
                user_id,
                is_admin,
                ..
            } => {
                assert_eq!(gid, group_id);
                assert_eq!(user_id, 20002);
                assert!(!is_admin);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // 2. Group ban emits GroupBanChanged and updates shut_up_timestamp
        sess.set_group_ban(group_id, 20002, 300).await.unwrap();
        let members = sess.fetch_group_members(group_id, false).await.unwrap();
        let bob = members.iter().find(|m| m.user_id == 20002).unwrap();
        assert!(bob.shut_up_timestamp > 0);
        match rx.recv().await.unwrap() {
            DomainEvent::GroupBanChanged {
                group_id: gid,
                operator_id,
                user_id,
                duration,
                ..
            } => {
                assert_eq!(gid, group_id);
                assert_eq!(operator_id, bot_id);
                assert_eq!(user_id, 20002);
                assert_eq!(duration, 300);
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // 3. Kick existing member decrements member_count and emits GroupMemberDecrease("kick")
        sess.set_group_kick(group_id, 20002, false).await.unwrap();
        let groups = sess.fetch_groups(false).await.unwrap();
        assert_eq!(groups[0].member_count, 2);
        let members = sess.fetch_group_members(group_id, false).await.unwrap();
        assert!(members.iter().all(|m| m.user_id != 20002));
        match rx.recv().await.unwrap() {
            DomainEvent::GroupMemberDecrease {
                group_id: gid,
                user_id,
                operator_id,
                sub_type,
                ..
            } => {
                assert_eq!(gid, group_id);
                assert_eq!(user_id, 20002);
                assert_eq!(operator_id, bot_id);
                assert_eq!(sub_type, "kick");
            }
            other => panic!("unexpected event: {other:?}"),
        }

        // Kicking non-existent member does not underflow/decrement again or emit duplicate event
        sess.set_group_kick(group_id, 20002, false).await.unwrap();
        let groups = sess.fetch_groups(false).await.unwrap();
        assert_eq!(groups[0].member_count, 2);
        assert!(rx.try_recv().is_err());

        // 4. Leave group removes group AND all its members, emitting GroupMemberDecrease("leave")
        sess.set_group_leave(group_id).await.unwrap();
        assert!(sess.fetch_groups(false).await.unwrap().is_empty());
        assert!(
            sess.fetch_group_members(group_id, false)
                .await
                .unwrap()
                .is_empty()
        );
        match rx.recv().await.unwrap() {
            DomainEvent::GroupMemberDecrease {
                group_id: gid,
                user_id,
                operator_id,
                sub_type,
                ..
            } => {
                assert_eq!(gid, group_id);
                assert_eq!(user_id, bot_id);
                assert_eq!(operator_id, bot_id);
                assert_eq!(sub_type, "leave");
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_sandbox_forward_messages_cap_and_monotonic_res_id() {
        let sess = SandboxSession::new(10001, "SandboxBot".to_string(), 888_001);
        sess.connect().await.unwrap();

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
            let res_id = sess
                .upload_forward_messages(Some(888_001), None, &nodes)
                .await
                .unwrap();
            assert!(
                res_id.starts_with(&format!("sandbox_fwd_{i}_")),
                "unexpected res_id prefix: {res_id}"
            );
            assert!(ids.insert(res_id.clone()));
            last_id = res_id;
        }

        assert_eq!(sess.forwards.len(), MAX_FORWARD_ENTRIES);
        let downloaded = sess.download_forward_messages(&last_id).await.unwrap();
        assert_eq!(downloaded.len(), 1);
    }
}
