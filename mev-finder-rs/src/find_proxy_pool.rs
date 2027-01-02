// ==============================
// Модуль поиска активного пула по заданной паре токенов, который станет нашим прокси пулом (будем добывать из него транзакции)
// ==============================

use alloy::primitives::{Address, B256, utils::format_units};
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::{
    cache,
    constants::USD_VOLUME_DECIMALS,
    gateways::{
        state_view::{PoolLiquidity, load_pool_liquidity},
        subgraph::SubgraphClient,
    },
    pools::{
        discovery::{FindPoolsForTokensRequest, find_pools_for_tokens},
        key::pool_id_from_key,
        queries::FIND_PROXY_POOL_CANDIDATES,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyPool {
    pub pool_id: B256,
    pub currency0: Address,
    pub currency1: Address,
    pub fee: u32,
    pub tick_spacing: i32,
    pub hooks: Address,
}

pub struct FindProxyPoolRequest {
    pub subgraph_url: String,
    pub api_key: String,
    pub rpc_url: String,
    pub state_view: Address,
    pub analysis_block: u64,
    pub from_block: u64,
    pub to_block: u64,
    pub token_a: Address,
    pub token_b: Address,
    /// Если задан, не выбираем максимум: используем этот proxy PoolId.
    pub proxy_pool_id: Option<B256>,
    pub max_candidates: usize,
}

#[derive(Serialize, Deserialize)]
pub struct FoundProxyPool {
    pub pool: ProxyPool,
    pub state: PoolLiquidity,
    pub discovered_count: usize,
    pub volume_usd: String,
    #[serde(skip)]
    pub cache_hit: bool,
}

pub async fn find_proxy_pool(request: FindProxyPoolRequest) -> Result<FoundProxyPool> {
    let (currency0, currency1) = if request.token_a < request.token_b {
        (request.token_a, request.token_b)
    } else {
        (request.token_b, request.token_a)
    };

    let cache_request = (
        request.state_view,
        request.analysis_block,
        request.from_block,
        request.to_block,
        currency0,
        currency1,
        request.proxy_pool_id,
        request.max_candidates,
    );
    let cached = cache::load_or_compute("proxy-pools-by-volume-v1", &cache_request, || {
        find_proxy_pool_uncached(request, currency0, currency1)
    })
    .await?;

    let mut result = cached.value;
    result.cache_hit = cached.cache_hit;
    Ok(result)
}

async fn find_proxy_pool_uncached(
    request: FindProxyPoolRequest,
    currency0: Address,
    currency1: Address,
) -> Result<FoundProxyPool> {
    let client = SubgraphClient::new(request.subgraph_url, request.api_key);
    let candidates = find_pools_for_tokens(FindPoolsForTokensRequest {
        client: &client,
        query: FIND_PROXY_POOL_CANDIDATES,
        currency0,
        currency1,
        hooks: Some(Address::ZERO),
        from_block: request.from_block,
        to_block: request.to_block,
    })
    .await?;

    let discovered_count = candidates.len();

    // Кандидаты уже отсортированы по торговому объёму за период.
    let candidates = candidates.into_iter().filter(|candidate| {
        request.proxy_pool_id.is_none_or(|id| candidate.pool_id == id)
    }).take(request.max_candidates);
    for candidate in candidates {
        // проверяем, что посчитнный pool_id вручную совпадает с тем, который нам вернулся. 
        let computed_pool_id = pool_id_from_key(
            candidate.currency0,
            candidate.currency1,
            candidate.fee,
            candidate.tick_spacing,
            candidate.hooks,
        )?;

        if computed_pool_id != candidate.pool_id {
            bail!("subgraph PoolId does not match computed PoolKey hash");
        }

        // Загружаем активную ликвидность пула на analysis_block.
        let state = load_pool_liquidity(
            &request.rpc_url,
            request.state_view,
            candidate.pool_id,
            request.analysis_block,
        )
        .await?;

        if state.active_liquidity == 0 {
            continue;
        }

        return Ok(FoundProxyPool {
            pool: ProxyPool {
                pool_id: candidate.pool_id,
                currency0: candidate.currency0,
                currency1: candidate.currency1,
                fee: candidate.fee,
                tick_spacing: candidate.tick_spacing,
                hooks: candidate.hooks,
            },
            state,
            discovered_count,
            volume_usd: format_units(candidate.volume_usd, USD_VOLUME_DECIMALS)?,
            cache_hit: false,
        });
    }

    Err(anyhow::anyhow!("no proxy pool has positive period volume and active liquidity at analysis_block"))
}
