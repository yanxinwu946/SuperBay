//! 本机时间。
//!
//! 界面只需要三种事实：现在几点、某个文件时间换算成本地时间、按固定格式打印。
//! 为此引入一个完整的日历库并不划算——格式化交给这里，时区与夏令时交给
//! Windows 自己算，二进制里只留下几十行。

use std::{
    fmt::Write as _,
    time::{SystemTime, UNIX_EPOCH},
};

use windows::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    Storage::FileSystem::FileTimeToLocalFileTime,
    System::{SystemInformation::GetLocalTime, Time::FileTimeToSystemTime},
};

/// 11644473600 秒：1601-01-01 到 1970-01-01 的间隔，FILETIME 的纪元偏移。
const FILETIME_EPOCH_TICKS: u128 = 116_444_736_000_000_000;

/// 本地时间的一个瞬间，精度到毫秒。
#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(crate) struct LocalTime {
    year: u16,
    month: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    millisecond: u16,
}

impl LocalTime {
    pub(crate) fn now() -> Self {
        let value = unsafe { GetLocalTime() };
        Self::from_systemtime(&value)
    }

    /// 文件时间转本地时间；超出可表示范围时返回 `None`，由调用方决定兜底文案。
    pub(crate) fn from_system(time: SystemTime) -> Option<Self> {
        let since = time.duration_since(UNIX_EPOCH).ok()?;
        let ticks = since.as_nanos() / 100 + FILETIME_EPOCH_TICKS;
        let utc = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut local = FILETIME::default();
        unsafe { FileTimeToLocalFileTime(&utc, &mut local) }.ok()?;
        let mut value = SYSTEMTIME::default();
        unsafe { FileTimeToSystemTime(&local, &mut value) }.ok()?;
        Some(Self::from_systemtime(&value))
    }

    fn from_systemtime(value: &SYSTEMTIME) -> Self {
        Self {
            year: value.wYear,
            month: value.wMonth,
            day: value.wDay,
            hour: value.wHour,
            minute: value.wMinute,
            second: value.wSecond,
            millisecond: value.wMilliseconds,
        }
    }

    /// `2026-12-14 21:25`
    pub(crate) fn minute(self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute
        )
    }

    /// `21:25:50`
    pub(crate) fn clock(self) -> String {
        format!("{:02}:{:02}:{:02}", self.hour, self.minute, self.second)
    }

    /// `2026-12-14 21:25:50.785`，日志用。
    pub(crate) fn stamp(self) -> String {
        let mut text = self.minute();
        let _ = write!(text, ":{:02}.{:03}", self.second, self.millisecond);
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting_is_zero_padded_and_fixed_width() {
        let time = LocalTime {
            year: 2026,
            month: 3,
            day: 7,
            hour: 9,
            minute: 4,
            second: 5,
            millisecond: 8,
        };
        assert_eq!(time.minute(), "2026-03-07 09:04");
        assert_eq!(time.clock(), "09:04:05");
        assert_eq!(time.stamp(), "2026-03-07 09:04:05.008");
    }

    #[test]
    fn system_times_convert_to_a_plausible_local_date() {
        let time = LocalTime::from_system(UNIX_EPOCH).expect("epoch is representable");
        assert!(
            time.year >= 1969,
            "epoch must map into a real calendar year"
        );
        assert!((1..=12).contains(&time.month));
        assert!((1..=31).contains(&time.day));
    }
}
