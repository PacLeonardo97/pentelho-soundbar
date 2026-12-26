//! Host telemetry and allowlisted Docker operations executed directly inside
//! `soundbot-server` when running inside a Linux Docker container with
//! `HOST_ADMIN_ENABLED=true`.

pub mod contracts;
pub mod docker;
pub mod system;
