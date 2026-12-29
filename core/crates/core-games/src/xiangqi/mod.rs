pub mod engine;
pub mod models;
pub mod rules;

use crate::{MiniGameDescriptor, MiniGameModule};

pub struct XiangqiGameModule;

impl MiniGameModule for XiangqiGameModule {
    fn descriptor(&self) -> MiniGameDescriptor {
        MiniGameDescriptor {
            id: "xiangqi".into(),
            name: "Yijie Xiangqi".into(),
            icon: "将".into(),
            subtitle: "Normal · Semi-Blind · Full-Blind".into(),
            description: "Chinese Chess with Normal, Semi-Blind (Jieqi), and Full-Blind modes, 10-tier parallel PIMC AI, assistant, full-game review, and host-authoritative channel play.".into(),
            supports_single_player: true,
            supports_local_two_player: true,
            supports_authoritative_multiplayer: true,
        }
    }
}
