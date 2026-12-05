//! Order side.

/// Which side of the book an order is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// A bid: buys at the order price or lower.
    Buy,
    /// An ask: sells at the order price or higher.
    Sell,
}

impl Side {
    /// The other side.
    ///
    /// ```
    /// use high_performance_matching_engine::Side;
    ///
    /// assert_eq!(Side::Buy.opposite(), Side::Sell);
    /// assert_eq!(Side::Sell.opposite(), Side::Buy);
    /// ```
    pub fn opposite(self) -> Side {
        match self {
            Side::Buy => Side::Sell,
            Side::Sell => Side::Buy,
        }
    }
}
