use alloy::{
    primitives::{
        Address, U160, U256,
        aliases::{I24, U24},
        keccak256,
    },
    sol_types::SolValue,
};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::Command,
    time::Instant,
};

use crate::{
    build_plan::EvaluationPlan,
    cache,
    chains::ethereum_mainnet::token_config,
    cli::{AmountMode, BacktestArgs},
    constants::SELECTED_ROUTE_LIMIT,
    find_proxy_transactions::{LoadProxyTransactionsRequest, load_proxy_transactions},
    gateways::state_view::load_pool_price,
    select_routes::SelectedRoutes,
    v4::PoolKey,
};

pub async fn run(mut args: BacktestArgs) -> Result<()> {
    let plan_bytes = fs::read(args.run_dir.join("plan.json"))?;
    let plan: EvaluationPlan = serde_json::from_slice(&plan_bytes)?;
    let selected: SelectedRoutes =
        serde_json::from_slice(&fs::read(args.run_dir.join("selected-routes.json"))?)?;
    ensure!(
        selected.source_plan_hash == keccak256(&plan_bytes),
        "selected routes belong to another plan"
    );
    ensure!(plan.chain_id == 1, "expected Ethereum Mainnet plan");
    let start_block = args.start_block.unwrap_or(plan.analysis_block + 1);
    ensure!(start_block > plan.analysis_block, "start_block must follow calibration analysis_block");
    ensure!(start_block <= args.end_block, "start_block must not be greater than end_block");
    let initial_block = start_block - 1;
    args.start_block = Some(start_block);
    ensure!(
        (1..=selected.selected_routes.len().min(5)).contains(&args.route_limit),
        "route_limit must be 1..=number of selected routes (max 5)"
    );
    ensure!(
        args.max_transactions > 0 && args.attempt_gas > 0 && args.liquidity != Some(0),
        "limits must be positive"
    );
    ensure!(
        args.baseline_fee <= 1_000_000 && args.target_fee <= 1_000_000,
        "invalid LP fee"
    );
    let p = plan.proxy_pool;
    let manager: Address = "0x000000000004444c5dc75cB358380D2e3dE08A90".parse()?;
    for token in [p.currency0, p.currency1] {
        ensure!(token_config(token).and_then(|config| config.usd_feed).is_some(),
            "no Chainlink USD feed configured for backtest token {token}");
    }
    let spacing = p.tick_spacing;
    ensure!(spacing > 0, "invalid tick spacing");
    let lower = args.tick_lower.unwrap_or(-887272 / spacing * spacing);
    let upper = args.tick_upper.unwrap_or(887272 / spacing * spacing);
    ensure!(
        lower < upper
            && lower >= -887272
            && upper <= 887272
            && lower % spacing == 0
            && upper % spacing == 0,
        "invalid LP range"
    );

    // загружаем прокси-транзакции из RPC 
    let observations = load_proxy_transactions(LoadProxyTransactionsRequest {
        rpc_url: args.rpc_url.clone(),
        expected_chain_id: plan.chain_id,
        pool_manager: manager,
        proxy_pool: p,
        from_block: start_block,
        to_block: args.end_block,
        max_transactions: args.max_transactions,
    })
    .await?
    .transactions;
    ensure!(
        !observations.is_empty(),
        "no eligible proxy swaps in the backtest block range"
    );
    // оставляем только нужные данные для каждой транзакции 
    let samples: Vec<_> = observations
        .iter()
        .map(|t| { // t имеет тип &ProxyTransaction 
            (
                t.block_number,
                t.block_timestamp,
                t.block_base_fee_per_gas,
                t.zero_for_one,
                t.amount_in,
                t.transaction_hash,
            )
        })
        .collect();
    let proxy_key = PoolKey {
        currency0: p.currency0,
        currency1: p.currency1,
        fee: U24::from(p.fee),
        tickSpacing: I24::try_from(spacing)?,
        hooks: p.hooks,
    };
    let mut routes = Vec::new();
    for choice in selected.selected_routes.iter().take(args.route_limit) {
        let route = &choice.route;
        let mut pools = Vec::new();
        for h in &route.hops {
            pools.push(PoolKey {
                currency0: h.currency0,
                currency1: h.currency1,
                fee: U24::from(h.fee),
                tickSpacing: I24::try_from(h.tick_spacing)?,
                hooks: h.hooks,
            });
        }
        routes.push((
            U256::from(choice.route_id),
            route.start_currency,
            choice.amount_in.parse::<u128>()?,
            choice.grid_ppm,
            pools,
        ));
    }
    // получаем адрес смарт-контракта StateView, через который бектест читает цену пула 
    let state_view = plan
        .request // Option<BuildPlanRequest>
        .as_ref() // Option<&BuildPlanRequest>
        .map(|r| r.state_view) // Option<Address> = Some(address) или None
        .unwrap_or("0x7fFE42C4a5DEeA5b0feC41C94C136Cf115597227".parse()?); // если None, то парсим хардкод в Address 
    let close = cache::load_or_compute( // получить цену прокси пула на конец --end_block. По ней бектест оценивает стоимость позиции в USDC 
        "backtest-closing-price-v1",
        &(plan.chain_id, state_view, p.pool_id, args.end_block),
        || load_pool_price(&args.rpc_url, state_view, p.pool_id, args.end_block),
    )
    .await?
    .value;
    let input = (
        manager,
        initial_block, // Foundry создаёт target и LP-позицию на начало окна бэктеста.
        proxy_key, 
        // I24 и U24 - это типы от Alloy 
        I24::try_from(lower)?, // try_from возвращает ошибку, если число не помещается.
        I24::try_from(upper)?,
        args.liquidity.unwrap_or(0),
        U24::from(args.baseline_fee), // тут точно знаем, что число помещается. try не нужен 
        U24::from(args.target_fee),
        U256::from(args.attempt_gas),
        routes,
        samples,
        close.sqrt_price_x96.parse::<U160>()?, // парсим строку в uint160 
        matches!(args.amount_mode, AmountMode::Proportional),
        args.zero_internalization_fee,
    )
        .abi_encode_params(); 
    // в файл config.json пишем аргументы нашего бектеста. 
    let config = json!({"parameters": &args, "analysis_block": plan.analysis_block, "initial_block": initial_block, "source_plan_hash": selected.source_plan_hash,
        "route_selection": if selected.selected_routes.iter().all(|route| route.gross_profit_usd.is_some()) { "chainlink_usd" } else { "legacy_raw" },
        "selected_route_limit": SELECTED_ROUTE_LIMIT, "selected_route_count": selected.selected_routes.len(),
        "selected_routes": &selected.selected_routes[..args.route_limit], "observations": observations}); // observations это прокси транзакции 
    let source = args.run_dir.canonicalize()?;
    let runs = Path::new(env!("CARGO_MANIFEST_DIR")).join("runs");
    let output_root = if source.starts_with(&runs) {
        source
    } else {
        runs
    }
    .join("backtests");
    let mode = match args.amount_mode {
        AmountMode::Fixed => "fixed",
        AmountMode::Proportional => "proportional",
    };
    let fee_mode = if args.zero_internalization_fee { "-zero-internalization-fee" } else { "" };
    let name = format!(
        "{mode}{fee_mode}-routes-{}-through-{}",
        args.route_limit, args.end_block
    );
    let dir = create_run_dir(&output_root, &name)?;
    // запускаем тест в Foundry. При ошибке удаляем директорию бектеста 
    if let Err(error) = run_foundry(&dir, &args.rpc_url, &config, &input, observations.len()) {
        fs::remove_dir_all(&dir)
            .with_context(|| format!("{error:#}; could not remove failed run {}", dir.display()))?;
        return Err(error);
    }
    Ok(())
}

fn create_run_dir(root: &Path, name: &str) -> Result<PathBuf> {
    fs::create_dir_all(root)?;
    for run in 1..=u64::MAX {
        let dir = root.join(format!("{name}-run-{run:02}"));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error).with_context(|| format!("could not create {}", dir.display()));
            }
        }
    }
    anyhow::bail!("no available run number in {}", root.display())
}

fn run_foundry(
    dir: &Path,
    rpc_url: &str,
    config: &serde_json::Value,
    input: &[u8],
    expected_swaps: usize,
) -> Result<()> {
    cache::write_json(&dir.join("config.json"), config)?;
    cache::write_json(
        &dir.join("valuation.json"),
        &json!({"baseline": {}, "protected": {}}),
    )?; 
    // пишем вход для смарт-контракта тестирования в abi файл 
    fs::write(dir.join("input.abi"), input)?;
    let foundry = Path::new(env!("CARGO_MANIFEST_DIR")).join("../mev-foundry");
    println!("backtest={}", dir.display());
    let start = Instant::now();
    let output = Command::new("forge")
        .current_dir(foundry)
        .args([
            "test",
            "--isolate",
            "--match-contract",
            "^HistoricalILBacktest$",
            "--match-test",
            "^test_backtest",
            "-vv",
        ])
        .env("MAINNET_RPC_URL", rpc_url)
        .env("IL_RUN_DIR", dir) // передаем в Forge директорию с конфигом бектеста 
        .env("FOUNDRY_PROFILE", "il")
        .output()
        .context("could not start forge")?;
    for bytes in [&output.stdout, &output.stderr] {
        eprint!(
            "{}",
            String::from_utf8_lossy(bytes).replace(rpc_url, "<archive RPC>") // конвертируем байты &[u8] в строку 
        );
    }
    ensure!(
        output.status.success(),
        "Foundry backtest failed with {}",
        output.status
    );
    for mode in ["baseline", "protected"] {
        let data = fs::read_to_string(dir.join(format!("{mode}.jsonl")))?;
        ensure!(
            data.lines().count() == expected_swaps,
            "incomplete {mode} results"
        );
        let mut failed_swaps = 0;
        for line in data.lines() {
            let row: SwapOutcome = serde_json::from_str(line)
                .with_context(|| format!("invalid {mode} swap result"))?;
            failed_swaps += usize::from(!row.swap_ok);
        }
        ensure!(
            failed_swaps == 0,
            "{mode}: {failed_swaps} of {expected_swaps} swaps failed despite Foundry PASS"
        );
    }
    cache::write_json(
        &dir.join("summary.json"),
        &json!({"transactions_per_mode": expected_swaps, "elapsed_ms": start.elapsed().as_millis()}),
    )?;
    Ok(())
}

#[derive(serde::Deserialize)]
struct SwapOutcome {
    swap_ok: bool,
}
