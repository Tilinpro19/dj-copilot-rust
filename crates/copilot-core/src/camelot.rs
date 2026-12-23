use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CamelotMode {
    /// Minor key ('A')
    A,
    /// Major key ('B')
    B,
}

impl fmt::Display for CamelotMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::A => write!(f, "A"),
            Self::B => write!(f, "B"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CamelotKey {
    /// Wheel number in 1..=12
    pub number: u8,
    pub mode: CamelotMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HarmonicRelation {
    Same,
    Adjacent,
    Relative,
    EnergyBoost,
    MoodShift,
    Clash,
}

impl CamelotKey {
    pub fn new(number: u8, mode: CamelotMode) -> Option<Self> {
        if (1..=12).contains(&number) {
            Some(Self { number, mode })
        } else {
            None
        }
    }

    /// Maps a tonic pitch class (0=C, 1=C#/Db, ..., 11=B) and `is_major` flag to Camelot notation.
    pub fn from_pitch_class(pitch_class: u8, is_major: bool) -> Option<Self> {
        let pc = pitch_class % 12;
        if is_major {
            // C=8B, G=9B, D=10B, A=11B, E=12B, B=1B, F#/Gb=2B, Db=3B, Ab=4B, Eb=5B, Bb=6B, F=7B
            let num = match pc {
                0 => 8,
                1 => 3,
                2 => 10,
                3 => 5,
                4 => 12,
                5 => 7,
                6 => 2,
                7 => 9,
                8 => 4,
                9 => 11,
                10 => 6,
                11 => 1,
                _ => unreachable!(),
            };
            Self::new(num, CamelotMode::B)
        } else {
            // Am=8A, Em=9A, Bm=10A, F#m=11A, C#m=12A, G#m/Abm=1A, D#m/Ebm=2A, Bbm=3A, Fm=4A, Cm=5A, Gm=6A, Dm=7A
            let num = match pc {
                0 => 5,
                1 => 12,
                2 => 7,
                3 => 2,
                4 => 9,
                5 => 4,
                6 => 11,
                7 => 6,
                8 => 1,
                9 => 8,
                10 => 3,
                11 => 10,
                _ => unreachable!(),
            };
            Self::new(num, CamelotMode::A)
        }
    }

    /// Parses standard musical key names like "A minor", "C major", "F#m", "Db maj", or Camelot ("8A").
    pub fn from_musical_key(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if let Ok(c) = Self::from_str(trimmed) {
            return Some(c);
        }

        let lower = trimmed.to_ascii_lowercase();
        let mut chars = lower.chars().peekable();
        let base_pc: i8 = match chars.next()? {
            'c' => 0,
            'd' => 2,
            'e' => 4,
            'f' => 5,
            'g' => 7,
            'a' => 9,
            'b' => 11,
            _ => return None,
        };

        let mut accidental: i8 = 0;
        if let Some(&next) = chars.peek() {
            match next {
                '#' | '♯' => {
                    accidental = 1;
                    chars.next();
                }
                'b' | '♭' => {
                    accidental = -1;
                    chars.next();
                }
                _ => {}
            }
        }

        let rest: String = chars.collect();
        let rest = rest.trim();
        let is_major = if rest.is_empty() || rest == "maj" || rest == "major" {
            true
        } else if rest == "m" || rest == "min" || rest == "minor" {
            false
        } else {
            return None;
        };

        let pc = (base_pc + accidental).rem_euclid(12) as u8;
        Self::from_pitch_class(pc, is_major)
    }

    /// Circular distance on the 12-hour wheel in 0..=6.
    pub fn wheel_distance(self, other: Self) -> u8 {
        let diff = self.number.abs_diff(other.number);
        diff.min(12 - diff)
    }

    /// Directed clockwise step from `self` to `other` in 0..12.
    pub fn clockwise_steps(self, other: Self) -> u8 {
        (other.number + 12 - self.number) % 12
    }
}

impl fmt::Display for CamelotKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.number, self.mode)
    }
}

impl FromStr for CamelotKey {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.trim().to_ascii_uppercase();
        if s.len() < 2 || s.len() > 3 {
            return Err(format!("invalid Camelot key: {s}"));
        }
        let (num_part, mode_part) = s.split_at(s.len() - 1);
        let number: u8 = num_part
            .parse()
            .map_err(|_| format!("invalid Camelot number: {s}"))?;
        let mode = match mode_part {
            "A" => CamelotMode::A,
            "B" => CamelotMode::B,
            _ => return Err(format!("invalid Camelot mode: {s}")),
        };
        Self::new(number, mode).ok_or_else(|| format!("Camelot number out of range: {s}"))
    }
}

/// Computes harmonic compatibility score (0..=100) and relationship label.
pub fn camelot_score(
    from: CamelotKey,
    to: CamelotKey,
    weak_tonality: bool,
) -> (f32, HarmonicRelation) {
    let same_mode = from.mode == to.mode;
    let dist = from.wheel_distance(to);
    let cw = from.clockwise_steps(to);

    let (base_score, relation) = if same_mode && dist == 0 {
        (100.0, HarmonicRelation::Same)
    } else if same_mode && dist == 1 {
        (90.0, HarmonicRelation::Adjacent)
    } else if !same_mode && dist == 0 {
        (85.0, HarmonicRelation::Relative)
    } else if same_mode && (cw == 2 || cw == 10) {
        (65.0, HarmonicRelation::EnergyBoost)
    } else if same_mode && (cw == 7 || cw == 5) {
        (55.0, HarmonicRelation::EnergyBoost)
    } else if !same_mode && dist == 1 {
        (60.0, HarmonicRelation::MoodShift)
    } else if dist == 2 {
        (35.0, HarmonicRelation::Clash)
    } else {
        (15.0, HarmonicRelation::Clash)
    };

    if weak_tonality {
        // Compress towards neutral (55.0) when key detection confidence is low
        let adjusted: f32 = 55.0 + (base_score - 55.0) * 0.45;
        (adjusted.clamp(0.0, 100.0), relation)
    } else {
        (base_score, relation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_camelot_and_musical_keys() {
        assert_eq!(
            CamelotKey::from_musical_key("A minor"),
            CamelotKey::new(8, CamelotMode::A)
        );
        assert_eq!(
            CamelotKey::from_musical_key("C major"),
            CamelotKey::new(8, CamelotMode::B)
        );
        assert_eq!(
            CamelotKey::from_musical_key("F#m"),
            CamelotKey::new(11, CamelotMode::A)
        );
        assert_eq!(
            CamelotKey::from_musical_key("Db maj"),
            CamelotKey::new(3, CamelotMode::B)
        );
        assert_eq!(
            CamelotKey::from_musical_key("12A"),
            CamelotKey::new(12, CamelotMode::A)
        );
    }

    #[test]
    fn scores_camelot_transitions() {
        let k8a = "8A".parse::<CamelotKey>().unwrap();
        let k9a = "9A".parse::<CamelotKey>().unwrap();
        let k8b = "8B".parse::<CamelotKey>().unwrap();
        let k2a = "2A".parse::<CamelotKey>().unwrap();

        assert_eq!(
            camelot_score(k8a, k8a, false),
            (100.0, HarmonicRelation::Same)
        );
        assert_eq!(
            camelot_score(k8a, k9a, false),
            (90.0, HarmonicRelation::Adjacent)
        );
        assert_eq!(
            camelot_score(k8a, k8b, false),
            (85.0, HarmonicRelation::Relative)
        );
        assert_eq!(camelot_score(k8a, k2a, false).1, HarmonicRelation::Clash);
    }

    #[test]
    fn wraps_around_wheel_12_to_1() {
        let k12a = "12A".parse::<CamelotKey>().unwrap();
        let k1a = "1A".parse::<CamelotKey>().unwrap();
        assert_eq!(k12a.wheel_distance(k1a), 1);
        assert_eq!(
            camelot_score(k12a, k1a, false),
            (90.0, HarmonicRelation::Adjacent)
        );
    }
}
