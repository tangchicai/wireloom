pub mod ipc {
    pub mod v1 {
        include!(concat!(env!("OUT_DIR"), "/wireloom.ipc.v1.rs"));
    }
}

pub mod wire {
    pub mod v1 {
        include!(concat!(env!("OUT_DIR"), "/wireloom.wire.v1.rs"));
    }
}

pub const IPC_PROTOCOL_MAJOR: u32 = 1;
pub const IPC_PROTOCOL_MINOR: u32 = 0;
pub const IPC_MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;

pub const WIRE_PROTOCOL_MAJOR: u32 = 1;
pub const WIRE_PROTOCOL_MINOR: u32 = 0;
pub const WIRE_MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
