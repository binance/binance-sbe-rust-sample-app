use serde::{Serialize, Serializer};
use std::fmt;

/// A decimal number represented as `mantissa * 10^exponent`.
#[derive(Clone, Copy)]
pub struct Decimal {
    mantissa: i64,
    exponent: i8,
}

impl Decimal {
    pub fn new(mantissa: i64, exponent: i8) -> Self {
        Self { mantissa, exponent }
    }
}

impl fmt::Display for Decimal {
    /// Formats the decimal as a plain string, e.g. `Decimal::new(12345, -2)` -> `"123.45"`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let digits = self.mantissa.unsigned_abs().to_string();
        let sign = if self.mantissa < 0 { "-" } else { "" };
        if self.exponent >= 0 {
            let zeros = "0".repeat(self.exponent as usize);
            return write!(f, "{sign}{digits}{zeros}");
        }
        let scale = self.exponent.unsigned_abs() as usize;
        // Left-pad with zeros so that there is at least one digit before the decimal point.
        let digits = format!("{digits:0>width$}", width = scale + 1);
        let (whole, frac) = digits.split_at(digits.len() - scale);
        write!(f, "{sign}{whole}.{frac}")
    }
}

impl Serialize for Decimal {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// A `[price, qty]` order book level, serialized like in the JSON depth streams.
#[derive(Serialize)]
pub struct PriceLevel(pub Decimal, pub Decimal);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trade {
    pub id: i64,
    pub price: Decimal,
    pub qty: Decimal,
    pub is_buyer_maker: bool,
    pub is_best_match: bool,
}

/// One decoded event from the SBE market data streams (`stream_1_0.xml`).
///
/// All timestamps are in microseconds.
#[allow(clippy::enum_variant_names)]
#[derive(Serialize)]
#[serde(tag = "event", rename_all_fields = "camelCase")]
pub enum StreamEvent {
    /// `<symbol>@trade` stream.
    TradesStreamEvent {
        event_time: i64,
        transact_time: i64,
        symbol: String,
        trades: Vec<Trade>,
    },
    /// `<symbol>@bestBidAsk` stream.
    BestBidAskStreamEvent {
        event_time: i64,
        book_update_id: i64,
        symbol: String,
        bid_price: Decimal,
        bid_qty: Decimal,
        ask_price: Decimal,
        ask_qty: Decimal,
    },
    /// `<symbol>@depth20` stream.
    DepthSnapshotStreamEvent {
        event_time: i64,
        book_update_id: i64,
        symbol: String,
        bids: Vec<PriceLevel>,
        asks: Vec<PriceLevel>,
    },
    /// `<symbol>@depth` stream.
    DepthDiffStreamEvent {
        event_time: i64,
        first_book_update_id: i64,
        last_book_update_id: i64,
        symbol: String,
        bids: Vec<PriceLevel>,
        asks: Vec<PriceLevel>,
    },
}

#[cfg(test)]
mod tests {
    use super::Decimal;

    #[test]
    fn formats_decimals() {
        let cases = [
            (12345, -2, "123.45"),
            (5, -3, "0.005"),
            (-5, -3, "-0.005"),
            (-12345, -2, "-123.45"),
            (100, -2, "1.00"),
            (0, -8, "0.00000000"),
            (42, 0, "42"),
            (42, 3, "42000"),
            (i64::MIN, -2, "-92233720368547758.08"),
        ];
        for (mantissa, exponent, expected) in cases {
            assert_eq!(Decimal::new(mantissa, exponent).to_string(), expected);
        }
    }
}
