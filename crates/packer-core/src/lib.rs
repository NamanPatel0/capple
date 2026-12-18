//! Core packing library for Capple.

/// Returns a basic health-check response from `packer-core`.
pub fn ping() -> &'static str {
    "pong from packer-core"
}

#[cfg(test)]
mod tests {
    use super::ping;

    #[test]
    fn ping_returns_expected_message() {
        assert_eq!(ping(), "pong from packer-core");
    }
}
