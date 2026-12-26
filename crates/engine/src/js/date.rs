//! Kalenderrechnung und das Lesen von Datumsangaben.

pub const DAY: f64 = 86_400_000.0;

/// Tage seit 1970 für ein Datum im gregorianischen Kalender
pub fn days(y: f64, m: f64, d: f64) -> f64 {
    let (y, m) = (y + (m / 12.0).floor(), m.rem_euclid(12.0));
    let y = if m < 2.0 { y - 1.0 } else { y };
    let mp = (m + 10.0).rem_euclid(12.0);
    let era = (y / 400.0).floor();
    let yoe = y - era * 400.0;
    let doy = ((153.0 * mp + 2.0) / 5.0).floor() + d - 1.0;
    let doe = yoe * 365.0 + (yoe / 4.0).floor() - (yoe / 100.0).floor() + doy;
    era * 146_097.0 + doe - 719_468.0
}

pub fn make(p: &[f64; 7]) -> f64 {
    let t = days(p[0], p[1], p[2]) * DAY + p[3] * 3_600_000.0 + p[4] * 60_000.0 + p[5] * 1000.0 + p[6];
    if t.abs() <= 8.64e15 { t } else { f64::NAN }
}

/// Jahr, Monat (ab 0), Tag, Stunde, Minute, Sekunde, Millisekunde, Wochentag
pub fn split(t: f64) -> [f64; 8] {
    let day = (t / DAY).floor();
    let ms = t - day * DAY;
    let z = day + 719_468.0;
    let era = (z / 146_097.0).floor();
    let doe = z - era * 146_097.0;
    let yoe = ((doe - (doe / 1460.0).floor() + (doe / 36_524.0).floor() - (doe / 146_096.0).floor()) / 365.0).floor();
    let doy = doe - (365.0 * yoe + (yoe / 4.0).floor() - (yoe / 100.0).floor());
    let mp = ((5.0 * doy + 2.0) / 153.0).floor();
    let d = doy - ((153.0 * mp + 2.0) / 5.0).floor() + 1.0;
    let m = if mp < 10.0 { mp + 2.0 } else { mp - 10.0 };
    let y = yoe + era * 400.0 + if m < 2.0 { 1.0 } else { 0.0 };
    [y, m, d, (ms / 3_600_000.0).floor(), (ms / 60_000.0).floor() % 60.0, (ms / 1000.0).floor() % 60.0, ms % 1000.0, (day + 4.0).rem_euclid(7.0)]
}

/// Abstand der Ortszeit zur Weltzeit in Minuten, zu einem Zeitpunkt
#[cfg(unix)]
pub fn local(t: f64) -> f64 {
    #[repr(C)]
    struct Tm {
        parts: [i32; 9],
        offset: std::ffi::c_long,
        zone: *const std::ffi::c_char,
    }
    unsafe extern "C" {
        fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
    }
    let secs = (t / 1000.0).floor() as i64;
    let mut tm = Tm { parts: [0; 9], offset: 0, zone: std::ptr::null() };
    // Beide Zeiger zeigen auf eigene, ausreichend große Werte.
    unsafe { localtime_r(&secs, &mut tm) };
    tm.offset as f64 / 60.0
}

#[cfg(windows)]
pub fn local(t: f64) -> f64 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SystemTimeToTzSpecificLocalTime(zone: *const u8, utc: *const [u16; 8], local: *mut [u16; 8]) -> i32;
    }
    let p = split((t / 1000.0).floor() * 1000.0);
    let utc = [p[0] as u16, p[1] as u16 + 1, 0, p[2] as u16, p[3] as u16, p[4] as u16, p[5] as u16, 0];
    let mut l = utc;
    // Beide Zeiger zeigen auf eigene SYSTEMTIME-Werte; ohne Zone gilt die eingestellte.
    if unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut l) } == 0 {
        return 0.0;
    }
    let at = |s: &[u16; 8]| make(&[f64::from(s[0]), f64::from(s[1]) - 1.0, f64::from(s[3]), f64::from(s[4]), f64::from(s[5]), f64::from(s[6]), 0.0]);
    (at(&l) - at(&utc)) / 60_000.0
}

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/// ISO-Angaben und die üblichen englischen Schreibweisen
pub fn parse(s: &str, zone: impl Fn(f64) -> f64) -> f64 {
    iso(s, &zone).or_else(|| loose(s, &zone)).unwrap_or(f64::NAN)
}

pub fn to_utc(t: f64, zone: &impl Fn(f64) -> f64) -> f64 {
    let guess = t - zone(t) * 60_000.0;
    t - zone(guess) * 60_000.0
}

fn iso(s: &str, zone: &impl Fn(f64) -> f64) -> Option<f64> {
    let s = s.trim();
    let b = s.as_bytes();
    let num = |from: usize, n: usize| s.get(from..from + n).filter(|p| p.bytes().all(|c| c.is_ascii_digit())).and_then(|p| p.parse::<f64>().ok());
    let mut p = [num(0, 4)?, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
    let mut i = 4;
    if b.get(i) == Some(&b'-') {
        p[1] = num(5, 2)? - 1.0;
        i = 7;
        if b.get(i) == Some(&b'-') {
            p[2] = num(8, 2)?;
            i = 10;
        }
    }
    if i == b.len() {
        return Some(make(&p)).filter(|_| p[1] < 12.0 && p[2] < 32.0);
    }
    if !matches!(b[i], b'T' | b't' | b' ') {
        return None;
    }
    p[3] = num(i + 1, 2)?;
    p[4] = num(i + 4, 2).filter(|_| b.get(i + 3) == Some(&b':'))?;
    i += 6;
    if b.get(i) == Some(&b':') {
        p[5] = num(i + 1, 2)?;
        i += 3;
        if matches!(b.get(i), Some(b'.' | b',')) {
            let n = b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
            p[6] = (format!("0.{}", &s[i + 1..i + 1 + n]).parse::<f64>().ok()? * 1000.0).floor();
            i += 1 + n;
        }
    }
    let t = make(&p);
    match b.get(i) {
        None => Some(to_utc(t, zone)),
        Some(b'Z' | b'z') if i + 1 == b.len() => Some(t),
        Some(sign @ (b'+' | b'-')) => {
            let h = num(i + 1, 2)?;
            let m = num(i + 4, 2).or(num(i + 3, 2)).unwrap_or(0.0);
            let off = (h * 60.0 + m) * 60_000.0;
            Some(if *sign == b'+' { t - off } else { t + off })
        }
        _ => None,
    }
}

fn loose(s: &str, zone: &impl Fn(f64) -> f64) -> Option<f64> {
    let (mut p, mut nums, mut month, mut offset, mut time) = ([f64::NAN, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0], Vec::new(), None, None, false);
    let cleaned = s.split('(').next()?.replace([',', '/'], " ");
    for w in cleaned.split_whitespace() {
        let low = w.to_ascii_lowercase();
        if let Some(m) = MONTHS.iter().position(|m| low.starts_with(m)) {
            month = Some(m as f64);
        } else if w.contains(':') {
            for (i, x) in w.split(':').enumerate().take(3) {
                p[3 + i] = x.split('.').next()?.parse().ok()?;
            }
            time = true;
        } else if low == "pm" && p[3] < 12.0 {
            p[3] += 12.0;
        } else if low == "am" && p[3] == 12.0 {
            p[3] = 0.0;
        } else if low == "gmt" || low == "utc" || low == "z" {
            offset = Some(0.0);
        } else if let Some(z) = low.trim_start_matches("gmt").trim_start_matches("utc").strip_prefix(['+', '-']).filter(|_| time) {
            let n: f64 = z.replace(':', "").parse().ok()?;
            let m = (n / 100.0).trunc() * 60.0 + n % 100.0;
            offset = Some(if low.contains('-') { -m } else { m });
        } else if let Ok(n) = low.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '.').parse::<f64>() {
            nums.push(n);
        } else if low.contains('-') {
            nums.extend(low.split('-').filter_map(|n| n.parse::<f64>().ok()));
        } else if !["mon", "tue", "wed", "thu", "fri", "sat", "sun", "am", "pm"].iter().any(|d| low.starts_with(d)) {
            return None;
        }
    }
    match (month, nums.as_slice()) {
        (Some(m), [a, b, ..]) => {
            p[1] = m;
            (p[2], p[0]) = if *a > 31.0 { (*b, *a) } else { (*a, *b) };
        }
        (None, [a, b, c, ..]) => {
            if *a > 31.0 { (p[0], p[1], p[2]) = (*a, b - 1.0, *c) } else { (p[1], p[2], p[0]) = (a - 1.0, *b, *c) }
        }
        _ => return None,
    }
    if p[0] < 50.0 {
        p[0] += 2000.0;
    } else if p[0] < 100.0 {
        p[0] += 1900.0;
    }
    let t = make(&p);
    Some(match offset {
        Some(o) => t - o * 60_000.0,
        None => to_utc(t, zone),
    })
}
