use ln_skill::LnMap;
use prism::{analyze_prism_ln, PrismOptions};

pub const LN_LOW_END_7K_ZERO_RATING: f64 = 10.8;
pub const LN_LOW_END_7K_TABLE_RATING: f64 = 20.0;
pub const LN_LOW_END_7K_TABLE_TAKEOVER: f64 = 3.6;
pub const LN_LOW_END_7K_BEND_FROM: f64 = 3.0;
pub const LN_LOW_END_7K_FLOOR: f64 = -0.5;

pub fn ln_low_end_7k_dan_for_rating(rating: f64) -> f64 {
    if !(rating > 0.0) {
        return LN_LOW_END_7K_FLOOR;
    }
    if rating <= LN_LOW_END_7K_ZERO_RATING {
        return LN_LOW_END_7K_FLOOR * (1.0 - rating / LN_LOW_END_7K_ZERO_RATING);
    }
    LN_LOW_END_7K_TABLE_TAKEOVER * (rating - LN_LOW_END_7K_ZERO_RATING) / (LN_LOW_END_7K_TABLE_RATING - LN_LOW_END_7K_ZERO_RATING)
}

pub fn ln_low_end_7k_bounded(level: f64) -> f64 {
    if !(level > LN_LOW_END_7K_BEND_FROM) {
        return jsmath::max(LN_LOW_END_7K_FLOOR, level);
    }
    let room = LN_LOW_END_7K_TABLE_TAKEOVER - LN_LOW_END_7K_BEND_FROM;
    LN_LOW_END_7K_BEND_FROM + room * (1.0 - jsmath::exp(-(level - LN_LOW_END_7K_BEND_FROM) / room))
}

pub fn ln_table_7k_reads_low_end(raw_dan: f64, boundary: Option<&str>) -> bool {
    boundary == Some("below") || (boundary.is_none() && raw_dan < LN_LOW_END_7K_TABLE_TAKEOVER)
}

pub fn ln_low_end_7k_dan(map: &LnMap, rate: f64, od: f64) -> Option<f64> {
    if map.key_count != 7 {
        return None;
    }
    let rating = analyze_prism_ln(map.notes, map.key_count, map.od, &PrismOptions { rate: Some(rate), od: Some(od), goal: None, overall_only: false })?;
    if !rating.is_finite() {
        return None;
    }
    Some(jsmath::round(ln_low_end_7k_bounded(ln_low_end_7k_dan_for_rating(rating)) * 100.0) / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_meets_its_two_ratings_and_stays_under_the_table() {
        assert!(ln_low_end_7k_dan_for_rating(LN_LOW_END_7K_ZERO_RATING).abs() < 1e-12);
        assert!((ln_low_end_7k_dan_for_rating(LN_LOW_END_7K_TABLE_RATING) - LN_LOW_END_7K_TABLE_TAKEOVER).abs() < 1e-12);
        assert_eq!(ln_low_end_7k_dan_for_rating(0.0), LN_LOW_END_7K_FLOOR);
        assert_eq!(ln_low_end_7k_dan_for_rating(f64::NAN), LN_LOW_END_7K_FLOOR);
        let mut previous = f64::NEG_INFINITY;
        let mut rating = 0.0;
        while rating <= 40.0 {
            let level = ln_low_end_7k_bounded(ln_low_end_7k_dan_for_rating(rating));
            assert!(level > previous && level < LN_LOW_END_7K_TABLE_TAKEOVER && level >= LN_LOW_END_7K_FLOOR);
            previous = level;
            rating += 0.25;
        }
    }
}
