use crate::platform;
use serde::Serialize;
use std::path::Path;

#[derive(Serialize)]
pub(super) struct Disk {
    pub total_bytes: u64,
    pub available_bytes: u64,
}

impl Disk {
    pub fn at(root: &Path) -> Option<Self> {
        let (total_bytes, available_bytes) = platform::disk_space(root)?;
        Some(Self {
            total_bytes,
            available_bytes,
        })
    }
}

#[test]
fn volume_capacity_is_at_least_the_available_space() {
    let disk = Disk::at(&std::env::temp_dir()).unwrap();
    assert!(disk.total_bytes > 0 && disk.available_bytes <= disk.total_bytes);
}

#[test]
fn missing_volume_has_no_capacity_estimate() {
    assert!(
        Disk::at(&std::env::temp_dir().join(format!("gobble-missing-{}", std::process::id())))
            .is_none()
    );
}
