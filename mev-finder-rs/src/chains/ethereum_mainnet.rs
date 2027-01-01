// Исторические holder-адреса используются только для локального финансирования
// direct replay в Anvil. Сам swap выполняет тестовый аккаунт Anvil.

use alloy::primitives::{Address, address};

// Маппинг названия токена и его адреса 
const USDC: Address = address!("A0b86991c6218b36c1d19d4a2e9eb0ce3606eb48");
const WETH: Address = address!("C02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2");
const USDT: Address = address!("dAC17F958D2ee523a2206206994597C13D831ec7"); 
const WBTC: Address = address!("2260FAC5E5542a773Aa44fBCfeDf7C193bc2C599");  
const cbBTC: Address = address!("cbB7C0000aB88B473b1f5aFd9ef808440eed33Bf"); 

pub fn parse_token_address(value: &str) -> Result<Address, String> {
    // as.str() возвращает Option<&str>
    match value.to_ascii_uppercase().as_str() {
        "USDC" => Ok(USDC),
        "WETH" => Ok(WETH),
        "USDT" => Ok(USDT), 
        "WBTC" => Ok(WBTC), 
        "CBBTC" => Ok(cbBTC), 
        // parse::<Address>() возвращает Result<Address, E>
        // E - тип ошибки, определенный реализацией трейта FromStr для Address 
        // то есть мы в первую очередь для типа определяем, что его можно получить из строки. 
        _ => value.parse::<Address>()
            .map_err(|_| format!("unknown token '{value}'.")),
    }
}

pub fn token_symbol(token: Address) -> Option<&'static str> {
    match token {
        USDC => Some("USDC"),
        WETH => Some("WETH"),
        USDT => Some("USDT"),
        _ => None,
    }
}

// держатели токенов, получить их на наш тестовый Anvil аккаунт 
const USDC_HOLDER: Address = address!("88e6A0c2dDD26FEEb64F039a2c41296FcB3f5640");
const WETH_HOLDER: Address = address!("4d5F47FA6A74757f35C14fD3a6Ef8E3C9BC514E8");

pub fn funding_holder_for_token(token: Address) -> Option<Address> {
    if token == USDC {
        Some(USDC_HOLDER)
    } else if token == WETH {
        Some(WETH_HOLDER)
    } else {
        None
    }
}
