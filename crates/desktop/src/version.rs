/// Zerlegt „v1.2.3“ in vergleichbare Zahlen.
pub fn number(version: &str) -> Vec<u32> {
    version.trim().trim_start_matches('v').split('.').map(|n| n.parse().unwrap_or(0)).collect()
}
