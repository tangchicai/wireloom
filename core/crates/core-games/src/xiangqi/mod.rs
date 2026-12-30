pub mod engine;
pub mod models;
pub mod rules;

use crate::MiniGameDescriptor;

pub const XIANGQI_DESCRIPTOR: MiniGameDescriptor = MiniGameDescriptor {
    id: "xiangqi",
    name: "Yijie Xiangqi",
    icon: "将",
    subtitle: "Normal · Semi-Blind · Full-Blind",
    description: "Chinese Chess with Normal, Semi-Blind (Jieqi), and Full-Blind modes, 10-tier parallel PIMC AI, assistant, full-game review, and host-authoritative channel play.",
    supports_single_player: true,
    supports_local_two_player: true,
    supports_authoritative_multiplayer: true,
};
