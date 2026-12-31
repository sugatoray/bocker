//! The command bridge between a Bocker client and the Linux guest that runs
//! containers for it. On macOS and Windows the client will reach the guest VM
//! over vsock; `BOCKER_HOST` points any client at an agent. Bocker has no
//! daemon, so the client sends a whole command line, and `bocker guest-agent`
//! runs it with the client's input, output, terminal and signals. The
//! protocol, path and client modules use only portable APIs, ready for the
//! macOS and Windows clients; the agent runs only on Linux.

#[cfg(engine)]
pub mod agent;
pub mod client;
pub mod http;
#[cfg(unix)]
pub mod mux;
#[cfg(windows)]
pub mod npipe;
pub mod paths;
pub mod protocol;
#[cfg(unix)]
pub mod splice;
