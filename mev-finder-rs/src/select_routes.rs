// ==============================
// Отбирает top-5 прибыльных маршрутов из результатов одного запуска.
// Оценивает прибыль через исторические цены Chainlink. Anvil не запускается.
// ==============================

use std::{collections::HashMap, fs, path::Path};

use alloy::primitives::{B256, I256, U256, keccak256, utils::format_units};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::{
    cache,
    constants::{SELECTED_ROUTE_LIMIT, USD_VOLUME_DECIMALS},
    find_proxy_transactions::ProxyTransaction,
    gateways::chainlink::{get_price_usd, value_usd_raw},
    route::Route,
};

// это тот JSON result, который сохраняет модуль execute_transaction.rs 
// там это просто JSON хардкод 
// поэтому здесь определяем, как это размаппить в структуру TransactionResult. 
// поэтому и нужна обертка (атрибут) Deserialize 
#[derive(Deserialize)]
struct TransactionResult {
    proxy_transaction: ProxyTransaction,
    #[serde(default)] // У пропущенных proxy-транзакций нет котировок, в таком случае это пустой массив 
    evaluations: Vec<RouteEvaluationResult>,
}

#[derive(Deserialize)]
struct RouteEvaluationResult {
    route_id: usize,
    route: Route,
    grid_ppm: u32,
    status: String,
    amount_in: Option<String>,
    amount_out: Option<String>,
    gross_profit: Option<String>,
    quoter_gas_estimate: Option<u64>,
}

// результат функции 
#[derive(Deserialize, Serialize)]
pub struct SelectedRoutes {
    pub schema_version: u32,
    pub source_plan_hash: B256,
    pub selected_routes: Vec<SelectedRoute>,
}

#[derive(Deserialize, Serialize)]
pub struct SelectedRoute {
    pub route_id: usize,
    pub route: Route,
    // Наблюдение, на котором этот маршрут показал свой максимум.
    pub source_proxy_transaction: ProxyTransaction,
    pub grid_ppm: u32,
    pub amount_in: String,
    pub amount_out: String,
    pub gross_profit: String, // это строковое значение! не числовое 
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gross_profit_usd: Option<String>,
    pub quoter_gas_estimate: u64,
}

// структура кандидата хранит прибыль в единой валюте для сравнения маршрутов.
struct Candidate {
    selected: SelectedRoute,
    gross_profit_usd_raw: U256,
}

// run_dir - это основая папка проверка конкретного пула на промежутке блоков 
// она создается еще в самом начале оркестратором 
// условно называется usdc-weth-{block_from}-{block_to} 
pub async fn select_routes(run_dir: &Path, rpc_url: Option<&str>) -> Result<SelectedRoutes> {
    let results_dir = run_dir.join("results");
    let plan_bytes = fs::read(run_dir.join("plan.json"))
        .with_context(|| format!("failed to read plan in {}", run_dir.display()))?;
    let mut best_by_route = HashMap::<usize, Candidate>::new(); // пары (id маршрута, кадидат - тот же маршрут с его текущим найденным gross_profit) 
    let mut prices = HashMap::new();

    // читаем все транзакции 
    for entry in fs::read_dir(&results_dir)
        .with_context(|| format!("failed to read results directory {}", results_dir.display()))?
    {
        let path = entry?.path(); 
        // file_name() возвращает  Option<&OsStr> 
        // and_then() вызывает замыкание, если имя существует, то есть равно Some() 
        // to_str() преобразует имя в Option<&str> (потому что имя файла может содержать байты, которые не являются UTF-8)
        if path.file_name().and_then(|name| name.to_str()) == Some("_summary.json")
            || path.extension().and_then(|extension| extension.to_str()) != Some("json")
        {
            continue;
        }

        let bytes = fs::read(&path)
            .with_context(|| format!("failed to read result {}", path.display()))?;
        let transaction_result: TransactionResult = serde_json::from_slice(&bytes)
            .with_context(|| format!("failed to decode result {}", path.display()))?;

        // для каждой транзакции идем по всем результатам хопов 
        for evaluation in transaction_result.evaluations {
            if evaluation.status != "ok" {
                continue;
            }

            // достаем результаты маршруты (только если все они есть) 
            // gross_profit можем не записать, если он и так нулевой 
            let (amount_in, amount_out, gross_profit, quoter_gas_estimate) = match (
                evaluation.amount_in,
                evaluation.amount_out,
                evaluation.gross_profit,
                evaluation.quoter_gas_estimate,
            ) {
                (Some(amount_in), Some(amount_out), Some(gross_profit), Some(gas)) => {
                    (amount_in, amount_out, gross_profit, gas)
                }
                _ => continue,
            };
            let gross_profit_value = gross_profit
                .parse::<I256>() // возвращает Result<I256, ParseSignedError>
                // .with_context() превращает в anyhow::Result<I256> 
                .with_context(|| format!("invalid gross_profit in {}", path.display()))?;
            if gross_profit_value <= I256::ZERO {
                continue;
            }

            let token = evaluation.route.start_currency;
            let block = transaction_result.proxy_transaction.block_number;
            let price = match prices.entry((token, block)) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) =>
                    entry.insert(get_price_usd(rpc_url, token, block).await?),
            };
            let gross_profit_usd_raw = value_usd_raw(gross_profit_value.unsigned_abs(), token, price)?;

            let candidate = Candidate {
                gross_profit_usd_raw,
                selected: SelectedRoute {
                    route_id: evaluation.route_id,
                    route: evaluation.route,
                    source_proxy_transaction: transaction_result.proxy_transaction,
                    grid_ppm: evaluation.grid_ppm,
                    amount_in,
                    amount_out,
                    gross_profit,
                    gross_profit_usd: Some(format_units(gross_profit_usd_raw, USD_VOLUME_DECIMALS)?),
                    quoter_gas_estimate,
                },
            };

            let should_replace = best_by_route
                .get(&candidate.selected.route_id) // находим текущий максимальный profit для текущего маршрута 
                .is_none_or(|best| candidate.gross_profit_usd_raw > best.gross_profit_usd_raw); // Метод для Option<T>. Возвращает true, если значение равно None или значение равно Some(x) и замыкание(x) == true 
            if should_replace {
                best_by_route.insert(candidate.selected.route_id, candidate);
            }
        }
    }

    // Отбираем топ самых прибыльных маршрутов 
    let mut candidates = best_by_route.into_values().collect::<Vec<_>>();
    candidates.sort_by_key(|candidate| (std::cmp::Reverse(candidate.gross_profit_usd_raw), candidate.selected.route_id));
    let selected_routes = candidates
        .into_iter()
        .take(SELECTED_ROUTE_LIMIT)
        .map(|candidate| candidate.selected)
        .collect::<Vec<_>>();

    ensure!(
        !selected_routes.is_empty(),
        "no positive route evaluations in {}",
        results_dir.display()
    );

    let selected = SelectedRoutes {
        schema_version: 1,
        source_plan_hash: keccak256(plan_bytes),
        selected_routes,
    };
    cache::write_json(&run_dir.join("selected-routes.json"), &selected)?;
    Ok(selected)
}
