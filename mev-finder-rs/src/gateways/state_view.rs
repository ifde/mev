// ==============================
// Чтение активной ликвидности и цены пула на заданном блоке через StateView.
// ==============================

use std::{future::Future, time::Duration};

use alloy::{
    eips::BlockId,
    primitives::{Address, B256},
    providers::{Provider, ProviderBuilder},
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::v4::IStateView;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PoolLiquidity {
    pub active_liquidity: u128,
}

#[derive(Serialize, Deserialize)]
pub struct PoolPrice {
    pub sqrt_price_x96: String,
}

pub async fn load_pool_liquidity(
    rpc_url: &str,
    state_view_address: Address,
    pool_id: B256,
    analysis_block: u64,
) -> Result<PoolLiquidity> {
    retry_state_view(pool_id, || async {
        let provider = state_view_provider(rpc_url).await?;
        let state_view = IStateView::new(state_view_address, provider);

        // Активная ликвидность L = (насколько "много" токенов лежит внутри пула) 
        // Чем больше L, тем меньше один своп сдвигает цену. 
        // x * y = L^2 = K.
        // whitepaper: https://app.uniswap.org/whitepaper-v3.pdf#page=2 
        // // и ликвидность (насколько "много" токенов лежит внутри пула). 
         оп сдвигает цену.
        let active_liquidity = state_view
            .getLiquidity(pool_id)
            .block(BlockId::number(analysis_block))
            .call()
            .await
            .context("StateView.getLiquidity failed")?;

        Ok(PoolLiquidity { active_liquidity })
    }).await
}

pub async fn load_pool_price(
    rpc_url: &str,
    state_view_address: Address,
    pool_id: B256,
    block: u64,
) -> Result<PoolPrice> {
    retry_state_view(pool_id, || async {
        let provider = state_view_provider(rpc_url).await?;
        let state_view = IStateView::new(state_view_address, provider);
        // Через getSlot0 получаем цену для итоговой оценки LP-позиции.
        let slot0 = state_view
            .getSlot0(pool_id)
            .block(BlockId::number(block))
            .call()
            .await
            .context("StateView.getSlot0 failed")?;

        Ok(PoolPrice { sqrt_price_x96: slot0.sqrtPriceX96.to_string() })
    }).await
}

async fn retry_state_view<T, F>(pool_id: B256, mut call: impl FnMut() -> F) -> Result<T>
where
    F: Future<Output = Result<T>>,
{
    const RETRY_DELAYS: [Duration; 3] = [
        Duration::from_secs(1),
        Duration::from_secs(2),
        Duration::from_secs(4),
    ];

    for delay in RETRY_DELAYS {
        match call().await {
            Ok(state) => return Ok(state),
            Err(error) if super::is_rate_limited(&format!("{error:#}")) => {
                eprintln!(
                    "StateView rate limited for {pool_id}; retrying in {}s",
                    delay.as_secs()
                );
                tokio::time::sleep(delay).await;
            }
            Err(error) => return Err(error),
        }
    }

    call().await
}

async fn state_view_provider(rpc_url: &str) -> Result<impl Provider> {
    let rpc_url = rpc_url
        .parse()
        .context("rpc_url must be a valid HTTP URL")?;

    let provider = ProviderBuilder::new().connect_http(rpc_url);

    let chain_id = provider
        .get_chain_id()
        .await
        .context("eth_chainId request failed")?;

    if chain_id != 1 {
        bail!("expected Ethereum Mainnet chain_id=1, got {chain_id}");
    }

    Ok(provider)
}

