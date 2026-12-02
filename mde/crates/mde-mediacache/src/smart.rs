//! Disk health (W1189) from `smartctl --json -H -A <device>`: a weekly short test feeds this, and anything but
//! Good raises a Home notification (a failing disk also stops new cache writes on that volume). Pure: it parses
//! the JSON text; running smartctl is the daemon's job.

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Health {
    Good,
    /// Worth telling the viewer, the disk still works.
    Warn(String),
    /// Stop writing to it.
    Failing(String),
    /// The output could not be read.
    Unknown,
}

pub const WARN_TEMP_C: i64 = 70;
pub const FAIL_TEMP_C: i64 = 80;

/// ATA attribute raw value by id (5 = reallocated sectors, 197 = pending sectors).
fn ata_raw(v: &Value, id: u64) -> Option<u64> {
    v["ata_smart_attributes"]["table"].as_array()?.iter().find(|a| a["id"].as_u64() == Some(id))?["raw"]["value"].as_u64()
}

pub fn assess(json: &str) -> Health {
    let Ok(v) = serde_json::from_str::<Value>(json) else { return Health::Unknown };
    let Some(passed) = v["smart_status"]["passed"].as_bool() else { return Health::Unknown };
    if !passed {
        return Health::Failing("the disk reports that it is failing".into());
    }
    // NVMe: a critical warning bit or most of the endurance used.
    if let Some(n) = v.get("nvme_smart_health_information_log") {
        if n["critical_warning"].as_u64().unwrap_or(0) != 0 {
            return Health::Failing("the drive raised a critical warning".into());
        }
        if n["percentage_used"].as_u64().unwrap_or(0) >= 90 {
            return Health::Warn("the drive has used over 90 % of its rated life".into());
        }
    }
    let temp = v["temperature"]["current"].as_i64();
    if temp.is_some_and(|t| t >= FAIL_TEMP_C) {
        return Health::Failing(format!("the disk is at {} \u{b0}C", temp.unwrap_or_default()));
    }
    if ata_raw(&v, 197).unwrap_or(0) > 0 {
        return Health::Warn("sectors are waiting to be remapped".into());
    }
    if ata_raw(&v, 5).unwrap_or(0) > 0 {
        return Health::Warn("the disk has remapped bad sectors".into());
    }
    if temp.is_some_and(|t| t >= WARN_TEMP_C) {
        return Health::Warn(format!("the disk is warm ({} \u{b0}C)", temp.unwrap_or_default()));
    }
    Health::Good
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ata(passed: bool, temp: i64, realloc: u64, pending: u64) -> String {
        format!(
            r#"{{"smart_status":{{"passed":{passed}}},"temperature":{{"current":{temp}}},
                "ata_smart_attributes":{{"table":[{{"id":5,"raw":{{"value":{realloc}}}}},{{"id":197,"raw":{{"value":{pending}}}}}]}}}}"#
        )
    }

    #[test]
    fn a_healthy_cool_disk_is_good() {
        assert_eq!(assess(&ata(true, 35, 0, 0)), Health::Good);
    }

    #[test]
    fn a_failed_self_assessment_is_failing() {
        assert!(matches!(assess(&ata(false, 35, 0, 0)), Health::Failing(_)));
    }

    #[test]
    fn bad_sectors_and_heat_warn_and_extreme_heat_fails() {
        assert!(matches!(assess(&ata(true, 35, 3, 0)), Health::Warn(m) if m.contains("remapped")));
        assert!(matches!(assess(&ata(true, 35, 0, 2)), Health::Warn(m) if m.contains("waiting")));
        assert!(matches!(assess(&ata(true, 72, 0, 0)), Health::Warn(m) if m.contains("warm")));
        assert!(matches!(assess(&ata(true, 80, 0, 0)), Health::Failing(m) if m.contains("80")));
        assert_eq!(assess(&ata(true, 69, 0, 0)), Health::Good, "just under the warning");
    }

    #[test]
    fn nvme_critical_warning_fails_and_worn_out_warns() {
        let n = |warn: u64, used: u64| format!(r#"{{"smart_status":{{"passed":true}},"nvme_smart_health_information_log":{{"critical_warning":{warn},"percentage_used":{used}}}}}"#);
        assert_eq!(assess(&n(0, 10)), Health::Good);
        assert!(matches!(assess(&n(4, 10)), Health::Failing(_)));
        assert!(matches!(assess(&n(0, 91)), Health::Warn(m) if m.contains("90 %")));
    }

    #[test]
    fn unreadable_output_is_unknown_not_good() {
        for bad in ["", "not json", "{}", r#"{"smart_status":{}}"#] {
            assert_eq!(assess(bad), Health::Unknown, "{bad:?}");
        }
    }
}
