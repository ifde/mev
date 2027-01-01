use std::{fs, path::{Path, PathBuf}};

use alloy::{eips::BlockNumberOrTag, primitives::{Address, B256, keccak256}, providers::{Provider, ProviderBuilder}};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value; // произвольное json значение 

use crate::{build_plan::EvaluationPlan, cache, chains::ethereum_mainnet::token_symbol, constants::SELECTED_ROUTE_LIMIT, select_routes::SelectedRoutes};

#[derive(Serialize)]
struct BlockWindow {
    from_block: Option<u64>,
    from_utc: Option<String>,
    to_block: u64,
    to_utc: Option<String>,
}

#[derive(Serialize)]
struct BacktestReport {
    run_directory: PathBuf,
    backtest_directory: PathBuf,
    calibration_window: BlockWindow,
    max_calibration_transactions: Option<usize>,
    calibration_transactions: usize,
    token_a: String,
    token_b: String,
    proxy_pool_id: B256,
    intermediate_tokens: Option<Vec<String>>,
    selected_route_limit: u64,
    selected_route_count: Option<u64>,
    backtest_window: BlockWindow,
    max_backtest_transactions: u64,
    backtest_transactions: u64,
    backtest_route_limit: u64,
    #[serde(rename = "Режим")]
    mode: String,
    baseline_fee_ppm: u64,
    target_fee_ppm: u64,
    zero_internalization_fee: bool,
    #[serde(rename = "Арбитражей")]
    arbitrages: String,
    #[serde(rename = "MEV начислено LP")]
    mev: String,
    #[serde(rename = "Комиссий начислено LP")]
    fees: String,
    #[serde(rename = "Доп. газ отправителей")]
    extra_gas: String,
    #[serde(rename = "MEV − доп. газ")]
    mev_minus_gas: String,
    hold: String,
    principal: String,
    lp_value: String,
    #[serde(rename = "IL = principal - hold")]
    il: String,
    #[serde(rename = "IL (%) = (principal - hold) / hold")]
    il_percent: String,
    #[serde(rename = "Снижение IL за счёт комиссий и MEV")]
    il_reduction: String,
    #[serde(rename = "Снижение IL (%)")]
    il_reduction_percent: Option<String>,
    #[serde(rename = "final IL")]
    final_il: String,
    #[serde(rename = "final IL (%) = (lp_value - hold) / hold")]
    final_il_percent: String,
    #[serde(rename = "Снижение IL по сравнению с baseline")]
    lp_value_gain: String,
    #[serde(rename = "Снижение IL по сравнению с baseline (%)")]
    lp_value_gain_percent: Option<String>,
}

pub async fn show_backtest(dir: &Path, rpc_url: Option<&str>) -> Result<()> {
    let config = cache::read_json::<Value>(&dir.join("config.json"))?
        .context("missing backtest config.json")?;
    let valuation = cache::read_json::<Value>(&dir.join("valuation.json"))?
        .context("missing backtest valuation.json")?;
    let summary = cache::read_json::<Value>(&dir.join("summary.json"))?
        .context("missing completed backtest summary.json")?;
    let parameters = &config["parameters"];
    let configured_run = PathBuf::from(parameters["run_dir"].as_str().context("missing run_dir")?);
    // В обычном запуске plan.json находится двумя уровнями выше каталога бэктеста.
    // Для внешнего run_dir используем путь из config.json.
    let run_dir = dir.parent().and_then(Path::parent)
        .filter(|path| path.join("plan.json").is_file())
        .unwrap_or(&configured_run);
    let plan_bytes = fs::read(run_dir.join("plan.json"))
        .context("failed to read calibration plan.json")?;
    let plan: EvaluationPlan = serde_json::from_slice(&plan_bytes)?;
    if let Some(hash) = config["source_plan_hash"].as_str() {
        ensure!(hash.parse::<B256>()? == keccak256(&plan_bytes), "backtest belongs to another calibration plan");
    }
    // В старых бэктестах в config сохранены только маршруты, переданные Router.
    let selected_route_count = match config["selected_route_count"].as_u64() {
        Some(count) => Some(count),
        None => cache::read_json::<SelectedRoutes>(&run_dir.join("selected-routes.json"))?
            .filter(|selected| selected.source_plan_hash == keccak256(&plan_bytes))
            .map(|selected| selected.selected_routes.len() as u64),
    };
    let request = plan.request.as_ref();
    let analysis_block = config["analysis_block"].as_u64().context("missing analysis_block")?;
    let calibration_window = block_window(
        request.map(|r| r.from_block),
        request.map_or(analysis_block, |r| r.to_block),
        rpc_url,
    ).await;
    let backtest_window = block_window(
        Some(parameters["start_block"].as_u64().unwrap_or(analysis_block + 1)),
        parameters["end_block"].as_u64().context("missing end_block")?,
        rpc_url,
    ).await;
    let baseline = read_rows(&dir.join("baseline.jsonl"))?;
    let protected = read_rows(&dir.join("protected.jsonl"))?;
    let expected = summary["transactions_per_mode"].as_u64()
        .context("missing transactions_per_mode")?;
    ensure!(
        expected > 0 && baseline.len() as u64 == expected && protected.len() == baseline.len(),
        "incomplete backtest results"
    );

    let mut arbitrages = 0;
    let mut mev = 0.0;
    let mut fees = 0.0;
    let mut extra_gas = 0.0;
    for (base, target) in baseline.iter().zip(&protected) {
        ensure!(
            base["transaction_hash"].as_str().is_some()
                && base["transaction_hash"] == target["transaction_hash"]
                && base["swap_ok"].as_bool() == Some(true)
                && target["swap_ok"].as_bool() == Some(true),
            "baseline and protected observations do not match"
        );
        // sqrtPriceX96 = sqrt(raw WETH / raw USDC) * 2^96.
        // Обратная цена переводит wei WETH в минимальные единицы USDC.
        let sqrt_price = number(target, "mark_sqrt_price_x96")?;
        ensure!(sqrt_price > 0.0, "invalid historical price");
        ensure!(sqrt_price == number(base, "mark_sqrt_price_x96")?, "historical prices differ");
        let usdc_raw_per_wei = (2_f64.powi(96) / sqrt_price).powi(2);

        if !target["executed_route_id"].is_null() {
            arbitrages += 1;
            let donation = number(target, "arb_profit_donated")?;
            let token = target["arb_token"].as_str().context("missing arbitrage token")?;
            if token.eq_ignore_ascii_case("0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48") {
                mev += donation;
            } else if token.eq_ignore_ascii_case("0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2") {
                mev += donation * usdc_raw_per_wei;
            } else {
                anyhow::bail!("unsupported arbitrage token: {token}");
            }
        }
        fees += number(target, "swap_fees0")? + number(target, "swap_fees1")? * usdc_raw_per_wei;
        extra_gas += (number(target, "gas_cost_wei_at_base_fee")?
            - number(base, "gas_cost_wei_at_base_fee")?) * usdc_raw_per_wei;
    }

    // IL и стоимость LP оцениваются по единой цене на конец бэктеста.
    let target = &valuation["protected"];
    let base = &valuation["baseline"];
    let lp_value = number(target, "lp_value_usdc_raw")?;
    let principal = number(target, "principal_usdc_raw")?;
    let hold = number(target, "hold_usdc_raw")?;
    ensure!(hold > 0.0, "hold value must be positive");
    ensure!(hold == number(base, "hold_usdc_raw")?, "baseline and protected hold values differ");
    let il = principal - hold;
    let il_reduction = lp_value - principal;
    let baseline_lp_value = number(base, "lp_value_usdc_raw")?;
    let lp_value_gain = lp_value - baseline_lp_value;
    let baseline_final_il = baseline_lp_value - hold;
    let final_il = lp_value - hold;
    let report = BacktestReport {
        run_directory: run_dir.to_path_buf(),
        backtest_directory: dir.to_path_buf(),
        calibration_window,
        max_calibration_transactions: request.map(|r| r.max_transactions),
        calibration_transactions: plan.transaction_plans.len(),
        token_a: token_label(request.map_or(plan.proxy_pool.currency0, |r| r.token_a)),
        token_b: token_label(request.map_or(plan.proxy_pool.currency1, |r| r.token_b)),
        proxy_pool_id: plan.proxy_pool.pool_id,
        intermediate_tokens: request.map(|r| r.intermediate_tokens.iter().copied().map(token_label).collect()),
        selected_route_limit: config["selected_route_limit"].as_u64().unwrap_or(SELECTED_ROUTE_LIMIT as u64),
        selected_route_count,
        backtest_window,
        max_backtest_transactions: parameters["max_transactions"].as_u64().context("missing max_transactions")?,
        backtest_transactions: expected,
        backtest_route_limit: parameters["route_limit"].as_u64().context("missing route_limit")?,
        mode: parameters["amount_mode"].as_str().context("missing amount_mode")?.to_owned(),
        baseline_fee_ppm: parameters["baseline_fee"].as_u64().context("missing baseline_fee")?,
        target_fee_ppm: parameters["target_fee"].as_u64().context("missing target_fee")?,
        zero_internalization_fee: parameters["zero_internalization_fee"].as_bool().unwrap_or(false),
        arbitrages: format!("{arbitrages} из {expected}"),
        mev: usdc(mev),
        fees: usdc(fees),
        extra_gas: usdc(extra_gas),
        mev_minus_gas: usdc(mev - extra_gas),
        hold: usdc(hold),
        principal: usdc(principal),
        lp_value: usdc(lp_value),
        il: usdc(il),
        il_percent: format!("{:.8}%", il / hold * 100.0),
        il_reduction: usdc(il_reduction),
        il_reduction_percent: (il != 0.0)
            .then(|| format!("{:.8}%", il_reduction / il.abs() * 100.0)),
        final_il: usdc(final_il),
        final_il_percent: format!("{:.8}%", final_il / hold * 100.0),
        lp_value_gain: usdc(lp_value_gain),
        // Модуль результата baseline позволяет сравнивать как прибыль, так и потери.
        lp_value_gain_percent: (baseline_final_il != 0.0)
            .then(|| format!("{:.8}%", lp_value_gain / baseline_final_il.abs() * 100.0)),
    };
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn token_label(token: Address) -> String {
    match token_symbol(token) {
        Some(symbol) => format!("{symbol} ({token})"),
        None => token.to_string(),
    }
}

async fn block_window(from: Option<u64>, to: u64, rpc_url: Option<&str>) -> BlockWindow {
    let from_utc = match from {
        Some(block) => block_utc(block, rpc_url).await,
        None => None,
    };
    BlockWindow {
        from_block: from,
        from_utc,
        to_block: to,
        to_utc: block_utc(to, rpc_url).await,
    }
}

async fn block_utc(block: u64, rpc_url: Option<&str>) -> Option<String> {
    let timestamp = cache::load_or_compute("block-timestamps-v1", &(1u64, block), || async {
        let rpc_url = rpc_url.context("MAINNET_RPC_URL is missing")?;
        let provider = ProviderBuilder::new().connect_http(rpc_url.parse()?);
        ensure!(provider.get_chain_id().await? == 1, "expected Ethereum Mainnet");
        let header = provider.get_header_by_number(BlockNumberOrTag::Number(block))
            .await?.context("block not found")?;
        Ok(header.timestamp)
    }).await;
    match timestamp {
        Ok(cached) => DateTime::<Utc>::from_timestamp(cached.value as i64, 0)
            .map(|date| date.format("%Y-%m-%d %H:%M:%S").to_string()),
        Err(_) => {
            eprintln!("UTC timestamp unavailable for block {block}; check MAINNET_RPC_URL and RPC connectivity");
            None
        }
    }
}

fn read_rows(path: &Path) -> Result<Vec<Value>> {
    fs::read_to_string(path)?
        .lines()
        .map(|line| serde_json::from_str(line).with_context(|| format!("invalid result in {}", path.display())))
        .collect()
}

// Foundry записывает большие числа строками, остальные — JSON-числами.
fn number(row: &Value, field: &str) -> Result<f64> {
    let value = &row[field]; 
    // as.str() возвращает Option<&str>
    // and_then() вызывает замыкание, если имя существует, то есть равно Some()  
    // ok() преобразует Result в Option 
    // "12.5".parse::<f64>().ok()  // Some(12.5)
    // "abc".parse::<f64>().ok()   // None 

    // если value = строка, то применяется parse::<f64> 
    let number = value.as_str().and_then(|s| s.parse::<f64>().ok()) 
        // иначе это может быть число, преобразуем сразу в число 
        .or_else(|| value.as_f64()).with_context(|| format!("missing or invalid {field}"))?;
    ensure!(number.is_finite(), "invalid {field}");
    Ok(number)
}

fn usdc(raw: f64) -> String {
    format!("{:.6} USDC", raw / 1_000_000.0)
}
