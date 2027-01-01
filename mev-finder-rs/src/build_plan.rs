// ==============================
// Создаёт EvaluationPlan: proxy pool, reference pools, routes и proxy transactions.
// ==============================

use alloy::primitives::{Address, B256};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use crate::{
    find_proxy_pool::{FindProxyPoolRequest, ProxyPool, find_proxy_pool},
    find_proxy_transactions::{LoadProxyTransactionsRequest, ProxyTransaction, load_proxy_transactions},
    find_reference_pools::{
        ReferenceSearchRequest, ValidatedReferencePool, find_validated_reference_pools,
    },
    route::{Route, RouteKind, find_three_pool_routes, find_two_pool_routes},
};

// весь buildRequest сохряняется в plan.json 
#[derive(Deserialize, Serialize)]
pub struct BuildPlanRequest {
    #[serde(skip)] // не сохряем API ключи в JSON (чтобы не было утечки данных) 
    pub subgraph_url: String,
    #[serde(skip)]
    pub api_key: String,
    #[serde(skip)]
    pub rpc_url: String,
    pub expected_chain_id: u64,
    pub pool_manager: Address,
    pub state_view: Address,
    pub analysis_block: u64,
    pub token_a: Address,
    pub token_b: Address,
    pub proxy_pool_id: Option<B256>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intermediate_tokens: Vec<Address>,
    pub from_block: u64,
    pub to_block: u64,
    pub max_transactions: usize,
    pub max_proxy_pool_candidates: usize,
    pub max_reference_pool_candidates: usize,
}

#[derive(Deserialize, Serialize)]
pub struct PlannedRoute {
    pub route_id: usize,
    pub route: Route,
}

#[derive(Deserialize, Serialize)]
pub struct RouteEvaluation {
    pub route_id: usize,
    pub amount_anchor: u128, // величина исходного свопа (понятно, что свопать более нее нет смысла, так как пропадет перевес в цене)
}

#[derive(Deserialize, Serialize)]
pub struct TransactionPlan {
    // все маршруты для конкретной транзакции
    // по сути, ее создает функция build_route_evaluations() ниже в этом файле
    pub proxy_transaction: ProxyTransaction,
    pub route_evaluations: Vec<RouteEvaluation>,
}

#[derive(Deserialize, Serialize)]
pub struct EvaluationPlan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<BuildPlanRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subgraph_id: Option<String>,
    // результат работы оркестратора: прокси пул, референс пулы, маршруты, конкретные evaluations (единицы работы Foundry)
    pub schema_version: u32, // версия формата вот этой структуры EvaluationPlan
    pub chain_id: u64,
    pub analysis_block: u64,
    pub proxy_pool: ProxyPool,
    pub reference_pools: Vec<ValidatedReferencePool>,
    pub routes: Vec<PlannedRoute>,
    pub transaction_plans: Vec<TransactionPlan>,
}

pub async fn build_plan(mut request: BuildPlanRequest) -> Result<EvaluationPlan> {
    ensure!(request.max_reference_pool_candidates > 0, "reference pool limit must be positive");
    request.intermediate_tokens.sort_unstable();
    request.intermediate_tokens.dedup();
    ensure!(
        request.intermediate_tokens.iter().all(|t| *t != request.token_a && *t != request.token_b),
        "intermediate tokens must differ from both proxy tokens"
    );
    let proxy = find_proxy_pool(FindProxyPoolRequest {
        subgraph_url: request.subgraph_url.clone(),
        api_key: request.api_key.clone(),
        rpc_url: request.rpc_url.clone(),
        state_view: request.state_view,
        analysis_block: request.analysis_block,
        from_block: request.from_block,
        to_block: request.to_block,
        token_a: request.token_a,
        token_b: request.token_b,
        proxy_pool_id: request.proxy_pool_id,
        max_candidates: request.max_proxy_pool_candidates,
    })
    .await?;

    let references = find_validated_reference_pools(ReferenceSearchRequest {
        subgraph_url: request.subgraph_url.clone(),
        api_key: request.api_key.clone(),
        rpc_url: request.rpc_url.clone(),
        state_view: request.state_view,
        analysis_block: request.analysis_block,
        from_block: request.from_block,
        to_block: request.to_block,
        proxy_pool: proxy.pool,
        intermediate_tokens: request.intermediate_tokens.clone(),
        max_reference_pools: request.max_reference_pool_candidates,
    })
    .await?;

    let reference_pools = references
        .pools
        .iter() // работает с ссылками типа ValidatedReferencePool 
        .map(|candidate| candidate.pool.clone())
        .collect::<Vec<_>>();
    let same_pair = reference_pools.iter()
        .filter(|pool| pool.currency0 == proxy.pool.currency0 && pool.currency1 == proxy.pool.currency1)
        .cloned()
        .collect::<Vec<_>>();
    let mut routes = find_two_pool_routes(&proxy.pool, &same_pair)?;
    routes.extend(find_three_pool_routes(
        &proxy.pool,
        &reference_pools,
        &request.intermediate_tokens,
    ));
    ensure!(!routes.is_empty(), "no two- or three-pool routes found");

    let transactions = load_proxy_transactions(LoadProxyTransactionsRequest {
        rpc_url: request.rpc_url.clone(),
        expected_chain_id: request.expected_chain_id,
        pool_manager: request.pool_manager,
        proxy_pool: proxy.pool,
        from_block: request.from_block,
        to_block: request.to_block,
        max_transactions: request.max_transactions,
    })
    .await?;

    let planned_routes = routes
        .into_iter()
        .enumerate()
        .map(|(route_id, route)| PlannedRoute { route_id, route })
        .collect::<Vec<_>>();

    let transaction_plans = transactions
        .transactions
        .iter()
        .map(|transaction| TransactionPlan {
            proxy_transaction: *transaction, // dereference transaction to make it an owned value (Copy) 
            route_evaluations: build_route_evaluations(&proxy.pool, &planned_routes, transaction),
        })
        .collect::<Vec<_>>();

    Ok(EvaluationPlan {
        schema_version: 1,
        chain_id: request.expected_chain_id,
        analysis_block: request.analysis_block,
        subgraph_id: request.subgraph_url.split_once("/subgraphs/id/")
            .map(|(_, id)| id.trim_end_matches('/'))
            .filter(|id| !id.is_empty() && id.bytes().all(|c| c.is_ascii_alphanumeric()))
            .map(str::to_owned),
        request: Some(request),
        proxy_pool: proxy.pool,
        reference_pools: references.pools,
        routes: planned_routes,
        transaction_plans,
    })
}

// принимает конкретную транзакцию и все возможные маршруты
// оставляет только потенциально прибыльные пары (transaction, route) для проверки
fn build_route_evaluations(
    proxy_pool: &ProxyPool,
    routes: &[PlannedRoute],
    transaction: &ProxyTransaction,
) -> Vec<RouteEvaluation> {
    let (user_input, user_output) = if transaction.zero_for_one {
        (proxy_pool.currency0, proxy_pool.currency1)
    } else {
        (proxy_pool.currency1, proxy_pool.currency0)
    };
    let mut evaluations = Vec::new();

    for planned_route in routes { // если прямой маршрут, то должны начать с токена, который до этого был куплен 
        let is_direct = planned_route.route.kind == RouteKind::Direct
            && planned_route.route.start_currency == user_output; // аналогично для обратного маршрута 
        let is_reverse = planned_route.route.kind == RouteKind::Reverse
            && planned_route.route.start_currency == user_input;

        // если маршрут ни тот, ни другой, то он точно не прибыльный, поэтому не добавляем его 
        if !is_direct && !is_reverse {
            continue;
        }

        let amount_anchor = if planned_route.route.start_currency == proxy_pool.currency0 {
            transaction.amount0.unsigned_abs()
        } else {
            transaction.amount1.unsigned_abs()
        };

        evaluations.push(RouteEvaluation {
            route_id: planned_route.route_id,
            amount_anchor,
        });
    }

    evaluations
}
