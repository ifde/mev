// ==============================
// Поиск Uniswap v4-пулов через Subgraph API.
// Вход: пара токенов, диапазон блоков и, при необходимости, hooks.
// ==============================

use std::collections::HashMap;

use alloy::primitives::{Address, B256, U256, utils::parse_units};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::json;

use crate::{
    constants::{SUBGRAPH_PAGE_SIZE, USD_VOLUME_DECIMALS},
    gateways::subgraph::SubgraphClient,
    pools::types::PoolCandidate,
};

// Вход поиска пулов для двух заданных токенов.
// Кверю query передаёт вызывающий модуль, чтобы он мог ограничить hook.
pub struct FindPoolsForTokensRequest<'a> {
    pub client: &'a SubgraphClient,
    pub query: &'a str,
    pub currency0: Address,
    pub currency1: Address,
    // None означает, что адрес hook не ограничиваем.
    pub hooks: Option<Address>,
    pub from_block: u64,
    pub to_block: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PoolsData {
    pools: Vec<GraphQlPool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphQlPool {
    id: String,
    token0: GraphQlToken,
    token1: GraphQlToken,
    fee: u32,
    tick_spacing: i32,
    hooks: String,
    liquidity: String,

    #[serde(rename = "totalValueLockedUSD")]
    // переименовываем поле, чтобы оно правильно считалось через serde
    // то есть в SubGraph оно называется totalValueLockedUSD
    total_value_locked_usd: String,

    tx_count: u64,
    #[serde(rename = "volumeUSD")]
    volume_usd: String,
}

#[derive(Deserialize)]
struct GraphQlToken {
    id: String,
}

pub async fn find_pools_for_tokens(
    request: FindPoolsForTokensRequest<'_>,
) -> Result<Vec<PoolCandidate>> {
    ensure!(request.from_block <= request.to_block, "invalid block range");
    let before_block = request.from_block.checked_sub(1)
        .context("from_block must be positive")?;
    let before = load_pools_at_block(&request, before_block).await?;
    let before_volumes: HashMap<_, _> = before.into_iter()
        .map(|pool| (pool.pool_id, pool.volume_usd))
        .collect();
    let mut candidates = load_pools_at_block(&request, request.to_block).await?;
    for pool in &mut candidates {
        // Если пул создан в течение периода, его начальный объём равен нулю.
        let before = before_volumes.get(&pool.pool_id).copied().unwrap_or(U256::ZERO);
        pool.volume_usd = pool.volume_usd.checked_sub(before)
            .context("cumulative volumeUSD decreased")?;
    }
    candidates.retain(|pool| !pool.volume_usd.is_zero());
    candidates.sort_by(|a, b| b.volume_usd.cmp(&a.volume_usd).then(a.pool_id.cmp(&b.pool_id)));
    Ok(candidates)
}

async fn load_pools_at_block(
    request: &FindPoolsForTokensRequest<'_>,
    block: u64,
) -> Result<Vec<PoolCandidate>> {
    let mut cursor = String::new();
    let mut candidates = Vec::new();
    loop {
        let mut variables = json!({
            "token0": request.currency0.to_string().to_lowercase(),
            "token1": request.currency1.to_string().to_lowercase(),
            "limit": SUBGRAPH_PAGE_SIZE,
            "block": block,
            "cursor": cursor,
        });
        if let Some(hooks) = request.hooks {
            variables["hooks"] = json!(hooks.to_string().to_lowercase());
        }
        let data: PoolsData = request.client.query(request.query, variables).await?;
        let count = data.pools.len();
        if let Some(last) = data.pools.last() {
            cursor = last.id.clone();
        }
        for raw_pool in data.pools {
            let pool_id = raw_pool
                .id
                .parse::<B256>()
                .context("subgraph pool id is not bytes32")?;

            let currency0 = raw_pool
                .token0
                .id
                .parse::<Address>()
                .context("subgraph token0 is not an address")?;

            let currency1 = raw_pool
                .token1
                .id
                .parse::<Address>()
                .context("subgraph token1 is not an address")?;

            let hooks = raw_pool
                .hooks
                .parse::<Address>()
                .context("subgraph hooks is not an address")?;

            if currency0 != request.currency0 || currency1 != request.currency1 {
                bail!("subgraph returned a pool that does not match the requested tokens");
            }

            if let Some(expected_hooks) = request.hooks {
                if hooks != expected_hooks {
                    bail!("subgraph returned a pool that does not match the requested hooks");
                }
            }

            // добавляем найденный пул в массив.
            // liquidity здесь только сохраненное значение Subgraph.
            // Позже StateView проверит фактическую ликвидность на analysis_block.
            candidates.push(PoolCandidate {
                pool_id,
                currency0,
                currency1,
                fee: raw_pool.fee,
                tick_spacing: raw_pool.tick_spacing,
                hooks,
                subgraph_liquidity: raw_pool
                    .liquidity
                    .parse::<u128>()
                    .context("subgraph liquidity does not fit u128")?,
                total_value_locked_usd: raw_pool.total_value_locked_usd,
                tx_count: raw_pool.tx_count,
                volume_usd: parse_units(&raw_pool.volume_usd, USD_VOLUME_DECIMALS)?.get_absolute(),
            });
        }

        if count < SUBGRAPH_PAGE_SIZE {
            break;
        }
    }
    Ok(candidates)
}
