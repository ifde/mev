use alloy::{
    eips::BlockId,
    primitives::{Address, U256, utils::format_units},
    providers::{Provider, ProviderBuilder},
    sol,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::{cache, chains::ethereum_mainnet::token_config, constants::USD_VOLUME_DECIMALS};

// достать из Chainlink цену токен 
sol! {
    #[sol(rpc)]
    interface AggregatorV3Interface {
        function decimals() external view returns (uint8);
        function latestRoundData() external view returns (
            uint80 roundId, int256 answer, uint256 startedAt,
            uint256 updatedAt, uint80 answeredInRound
        );
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FeedPrice {
    pub answer: U256,
    pub decimals: u8,
    pub updated_at: u64,
}

pub async fn get_price_usd(rpc_url: Option<&str>, token: Address, block: u64) -> Result<FeedPrice> {
    //получаем Chainlink feed для конкретного токена. 
    let feed = token_config(token).and_then(|config| config.usd_feed)
        .with_context(|| format!("no Chainlink USD feed configured for {token}"))?; 
    // достаем из найденного feed цену токена на заданном блоке. 
    let cached = cache::load_or_compute("chainlink-usd-v1", &(1u64, feed, block), || async {
        let rpc_url = rpc_url.context("MAINNET_RPC_URL is required for uncached Chainlink prices")?;
        let provider = ProviderBuilder::new().connect_http(rpc_url.parse()?);
        ensure!(provider.get_chain_id().await? == 1, "expected Ethereum Mainnet for Chainlink prices");
        let oracle = AggregatorV3Interface::new(feed, provider);
        let at = BlockId::number(block);
        let decimals = oracle.decimals().block(at).call().await?;
        let round = oracle.latestRoundData().block(at).call().await?;
        ensure!(round.answer.is_positive() && !round.updatedAt.is_zero(), "invalid Chainlink price for {feed} at {block}");
        Ok(FeedPrice { answer: round.answer.unsigned_abs(), decimals,
            updated_at: u64::try_from(round.updatedAt)? })
    }).await?;
    Ok(cached.value)
}

// Целочисленная USD-оценка с 36 десятичными знаками для сравнения маршрутов. 
// Допустим у USDT размерность 6 десятичных знаков 
// Цена в Chainlink имеет размерность 16 десятичных знаков 
// тогда количество * цена будет иметь размерность 6 + 16 = 22 десятичных знака. 
// И для получения 36 десятичных знаков мы еще умножаем на 10 ^ (14) 
pub fn value_usd_raw(amount: U256, token: Address, price: &FeedPrice) -> Result<U256> {
    let decimals = token_config(token).context("unknown token decimals")?.decimals;
    let exponent = USD_VOLUME_DECIMALS.checked_sub(decimals.checked_add(price.decimals).context("invalid precision")?)
        .context("unsupported token or feed precision")?;
    amount.checked_mul(price.answer)
        .and_then(|value| value.checked_mul(U256::from(10).pow(U256::from(exponent))))
        .context("USD valuation overflow")
}

// 1. переводим цену в обычный формат (без домножения на размерность) 
// 2. Делам на размерность токена, чтобы получить цену на минимальную единицу токена 
pub fn price_per_raw_unit(token: Address, price: &FeedPrice) -> Result<f64> {
    let decimals = token_config(token).context("unknown token decimals")?.decimals;
    Ok(format_units(price.answer, price.decimals)?.parse::<f64>()? / 10_f64.powi(i32::from(decimals)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chains::ethereum_mainnet::{USDC, WETH};

    #[test]
    fn compares_profit_across_token_decimals() {
        let usdc = FeedPrice { answer: U256::from(100_000_000u64), decimals: 8, updated_at: 1 };
        let weth = FeedPrice { answer: U256::from(100_000_000_000u64), decimals: 8, updated_at: 1 };
        let two_usdc = value_usd_raw(U256::from(2_000_000u64), USDC, &usdc).unwrap();
        let one_dollar_of_weth = value_usd_raw(U256::from(1_000_000_000_000_000u64), WETH, &weth).unwrap();
        assert!(two_usdc > one_dollar_of_weth);
        assert_eq!(two_usdc, one_dollar_of_weth * U256::from(2));
    }
}
