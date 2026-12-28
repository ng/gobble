use crate::command::ReadCommand;
use serde::Serialize;
use std::{path::Path, process::Command};

#[derive(Serialize)]
pub(super) struct Disk {
    pub total_bytes: u64,
    pub available_bytes: u64,
}

impl Disk {
    pub fn at(root: &Path) -> Option<Self> {
        let output = Command::new("df")
            .arg("-Pk")
            .arg(root)
            .env("LC_ALL", "C")
            .read_output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        Self::parse(&String::from_utf8_lossy(&output.stdout))
    }

    fn parse(text: &str) -> Option<Self> {
        // POSIX df -Pk. Locate the numeric columns even if the device or mount name has spaces.
        let fields: Vec<_> = text.lines().nth(1)?.split_whitespace().collect();
        fields.windows(4).find_map(|cols| {
            cols[3].strip_suffix('%')?.parse::<u64>().ok()?;
            cols[1].parse::<u64>().ok()?;
            Some(Self {
                total_bytes: cols[0].parse::<u64>().ok()?.checked_mul(1024)?,
                available_bytes: cols[2].parse::<u64>().ok()?.checked_mul(1024)?,
            })
        })
    }
}

#[test]
fn reads_volume_capacity_and_available_blocks_independently() {
    let disk = Disk::parse("header\nMy Disk 1000 600 350 63% /mount point\n").unwrap();
    assert_eq!(disk.total_bytes, 1024000);
    assert_eq!(disk.available_bytes, 358400);
    assert!(Disk::parse("header\nmissing data").is_none());
}

#[test]
fn missing_volume_has_no_capacity_estimate() {
    assert!(
        Disk::at(&std::env::temp_dir().join(format!("gobble-missing-{}", std::process::id())))
            .is_none()
    );
}
