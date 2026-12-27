use crate::i18n::Locale;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LocalParts {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    min: u32,
    sec: u32,
}

fn to_local_parts(ms: u64) -> Option<LocalParts> {
    if ms == 0 {
        return None;
    }
    let secs = (ms / 1000) as i64;
    #[cfg(unix)]
    {
        let t = secs as libc::time_t;
        let mut tm = std::mem::MaybeUninit::<libc::tm>::zeroed();
        // SAFETY: `localtime_r` is thread-safe and writes into stack `tm`.
        let ptr = unsafe { libc::localtime_r(&t, tm.as_mut_ptr()) };
        if !ptr.is_null() {
            let tm = unsafe { tm.assume_init() };
            return Some(LocalParts {
                year: tm.tm_year + 1900,
                month: (tm.tm_mon + 1).max(1) as u32,
                day: tm.tm_mday.max(1) as u32,
                hour: tm.tm_hour.max(0) as u32,
                min: tm.tm_min.max(0) as u32,
                sec: tm.tm_sec.clamp(0, 59) as u32,
            });
        }
    }
    #[cfg(windows)]
    {
        #[repr(C)]
        struct CrtTm {
            tm_sec: i32,
            tm_min: i32,
            tm_hour: i32,
            tm_mday: i32,
            tm_mon: i32,
            tm_year: i32,
            tm_wday: i32,
            tm_yday: i32,
            tm_isdst: i32,
        }
        unsafe extern "C" {
            fn _localtime64_s(tm: *mut CrtTm, time: *const i64) -> i32;
        }
        let mut tm = std::mem::MaybeUninit::<CrtTm>::zeroed();
        // SAFETY: `_localtime64_s` is thread-safe UCRT function writing into stack `tm`.
        if unsafe { _localtime64_s(tm.as_mut_ptr(), &secs) } == 0 {
            let tm = unsafe { tm.assume_init() };
            return Some(LocalParts {
                year: tm.tm_year + 1900,
                month: (tm.tm_mon + 1).max(1) as u32,
                day: tm.tm_mday.max(1) as u32,
                hour: tm.tm_hour.max(0) as u32,
                min: tm.tm_min.max(0) as u32,
                sec: tm.tm_sec.clamp(0, 59) as u32,
            });
        }
    }
    let day_secs = secs.rem_euclid(86_400) as u32;
    Some(LocalParts {
        year: 1970,
        month: 1,
        day: 1,
        hour: day_secs / 3600,
        min: (day_secs % 3600) / 60,
        sec: day_secs % 60,
    })
}

/// Short message timestamp (`HH:mm`), shown by default.
pub fn format_short_time(ms: u64) -> String {
    match to_local_parts(ms) {
        Some(p) => format!("{:02}:{:02}", p.hour, p.min),
        None => String::new(),
    }
}

/// Full message timestamp (`YYYY-MM-DD HH:mm:ss`), toggled when clicking a message's timestamp.
pub fn format_full_time(ms: u64) -> String {
    match to_local_parts(ms) {
        Some(p) => format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            p.year, p.month, p.day, p.hour, p.min, p.sec
        ),
        None => String::new(),
    }
}

/// Local calendar date tuple `(year, month, day)` for grouping messages by date.
pub fn local_date_key(ms: u64) -> Option<(i32, u32, u32)> {
    to_local_parts(ms).map(|p| (p.year, p.month, p.day))
}

/// Formatted sticky top-center date pill label.
pub fn format_date_pill(ms: u64, locale: Locale) -> String {
    match to_local_parts(ms) {
        Some(p) => match locale {
            Locale::ZhHans => format!("{}年{:02}月{:02}日", p.year, p.month, p.day),
            Locale::EnUs => format!("{:04}-{:02}-{:02}", p.year, p.month, p.day),
        },
        None => String::new(),
    }
}
