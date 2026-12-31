//! Timeline frame numbers are integral. Do not accumulate rounded durations.
//! Both ends of an interval map independently onto the external clock.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{fmt, str::FromStr};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rate {
    pub num: i64,
    pub den: i64,
}
impl From<i64> for Rate {
    fn from(num: i64) -> Self {
        Self { num, den: 1 }
    }
}
impl FromStr for Rate {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        let r = match s.trim() {
            "23.976" | "23.98" | "24000/1001" => Self {
                num: 24000,
                den: 1001,
            },
            "29.97" | "30000/1001" => Self {
                num: 30000,
                den: 1001,
            },
            "59.94" | "60000/1001" => Self {
                num: 60000,
                den: 1001,
            },
            "47.952" | "48000/1001" => Self {
                num: 48000,
                den: 1001,
            },
            "119.88" | "120000/1001" => Self {
                num: 120000,
                den: 1001,
            },
            s => Self::from(
                s.trim_end_matches("/1")
                    .parse::<i64>()
                    .context("请使用 1–120 的整数帧率或标准分数帧率，如 30000/1001")?,
            ),
        };
        r.check()?;
        Ok(r)
    }
}
impl fmt::Display for Rate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.den == 1 {
            write!(f, "{}", self.num)
        } else {
            write!(f, "{}/{}", self.num, self.den)
        }
    }
}
impl Rate {
    pub fn parse(v: &Value, default: Self) -> Result<Self> {
        if v.is_null() {
            return Ok(default);
        }
        if v.is_object() {
            let r: Self = serde_json::from_value(v.clone())?;
            r.check()?;
            return Ok(r);
        }
        if let Some(s) = v.as_str() {
            return s.parse();
        }
        v.to_string().parse()
    }
    pub fn infer(hz: f64) -> Self {
        for num in [24000, 30000, 48000, 60000, 120000] {
            if (hz - num as f64 / 1001.).abs() < 0.0001 {
                return Self { num, den: 1001 };
            }
        }
        Self::from((hz.round() as i64).clamp(1, 120))
    }
    pub fn check(self) -> Result<()> {
        ensure!(
            matches!(
                (self.num, self.den),
                (1..=120, 1) | (24000 | 30000 | 48000 | 60000 | 120000, 1001)
            ),
            "无效的工程帧率"
        );
        Ok(())
    }
    pub fn nominal(self) -> i64 {
        (self.num + self.den / 2) / self.den
    }
    pub fn hz(self) -> f64 {
        self.num as f64 / self.den as f64
    }
    pub fn sec(self, n: i64) -> f64 {
        (n as i128 * self.den as i128) as f64 / self.num as f64
    }
    pub fn ticks(self, n: i64, units: i64) -> i64 {
        let v = n as i128 * self.den as i128 * units as i128;
        ((v + v.signum() * (self.num / 2) as i128) / self.num as i128) as i64
    }
    pub fn frame(self, units: i64, scale: i64) -> i64 {
        let div = scale as i128 * self.den as i128;
        let v = units as i128 * self.num as i128;
        ((v + v.signum() * (div / 2)) / div) as i64
    }
    pub fn samples(self, n: i64) -> i64 {
        self.ticks(n, 48000)
    }
    pub fn frames(self, seconds: i64) -> i64 {
        self.frame(seconds, 1)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_audio_and_text_boundaries() {
        for s in ["24000/1001", "29.97", "59.94", "30"] {
            let r: Rate = s.parse().unwrap();
            assert_eq!(r.samples(r.num), 48000 * r.den);
            for i in [-51001, -100, -1, 0, 1, 10, 100, 20917, 51001, 10003001] {
                assert_eq!(r.frame(r.ticks(i, 1000), 1000), i)
            }
            assert_eq!(
                (0..50000)
                    .map(|t| r.samples(t + 1) - r.samples(t))
                    .sum::<i64>(),
                r.samples(50000)
            )
        }
    }
}
