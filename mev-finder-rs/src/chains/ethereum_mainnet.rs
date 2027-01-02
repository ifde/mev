// Исторические holder-адреса используются только для локального финансирования
// direct replay в Anvil. Сам swap выполняет тестовый аккаунт Anvil.

use alloy::primitives::{Address, address};

// Маппинг названия токена и его адреса 
pub const USDC: Address = address!("A0b86991c6218b36c1d19d4a2e9eb0ce3606eb48");
pub const WETH: Address = address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2");
const USDT: Address = address!("dAC17F958D2ee523a2206206994597C13D831ec7");
const WBTC: Address = address!("2260FAC5E5542a773Aa44fBCfeDf7C193bc2C599");
const CBBTC: Address = address!("cbB7C0000aB88B473b1f5aFd9ef808440eed33Bf");

pub struct TokenConfig {
    pub symbol: &'static str,
    pub address: Address,
    pub decimals: u8,
    pub usd_feed: Option<Address>,
    pub funding_holder: Option<Address>,
}

const TOKENS: [TokenConfig; 5] = [
    TokenConfig { symbol: "USDC", address: USDC, decimals: 6,
        usd_feed: Some(address!("8fFfFfd4AfB6115b954Bd326cbe7B4BA576818f6")),
        funding_holder: Some(address!("88e6A0c2dDD26FEEb64F039a2c41296FcB3f5640")) },
    TokenConfig { symbol: "WETH", address: WETH, decimals: 18,
        usd_feed: Some(address!("5f4eC3Df9cbd43714FE2740f5E3616155c5b8419")),
        funding_holder: Some(address!("4d5F47FA6A74757f35C14fD3a6Ef8E3C9BC514E8")) },
    TokenConfig { symbol: "USDT", address: USDT, decimals: 6,
        usd_feed: Some(address!("3E7d1eAB13ad0104d2750B8863b489D65364e32D")),
        funding_holder: Some(address!("f977814e90da44bfa03b6295a0616a897441acec")) },
    TokenConfig { symbol: "WBTC", address: WBTC, decimals: 8, usd_feed: None, funding_holder: None },
    TokenConfig { symbol: "cbBTC", address: CBBTC, decimals: 8, usd_feed: None, funding_holder: None },
];

pub fn token_config(token: Address) -> Option<&'static TokenConfig> {
    TOKENS.iter().find(|config| config.address == token)
}

pub fn parse_token_address(value: &str) -> Result<Address, String> {
    if let Some(config) = TOKENS.iter().find(|config| config.symbol.eq_ignore_ascii_case(value)) {
        return Ok(config.address);
    }
    // parse::<Address>() возвращает Result<Address, E>, E определяется FromStr.
    value.parse::<Address>().map_err(|_| format!("unknown token '{value}'."))
}

pub fn token_symbol(token: Address) -> Option<&'static str> {
    token_config(token).map(|config| config.symbol)
}

pub fn funding_holder_for_token(token: Address) -> Option<Address> {
    token_config(token).and_then(|config| config.funding_holder)
}
