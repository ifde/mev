pub mod anvil;
pub mod chainlink;
pub mod erc20;
pub mod pool_manager;
pub mod quoter;
pub mod state_view;
pub mod subgraph;

pub fn is_rate_limited(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    message.contains("http 429")
        || message.contains("http error 429")
        || message.contains("too many requests")
}
