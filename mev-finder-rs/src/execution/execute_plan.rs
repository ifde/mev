// ==============================
// принимает на вход evaluation plan, который создается модулем build_plan.rs
// Далее исполняет все маршруты из этого плана 
// Для каждой транзакци под капотом вызывается execute_transaction.rs 
// ==============================

use std::{collections::BTreeMap, fs, path::PathBuf, time::Instant};

use alloy::primitives::{Address, B256, I256, keccak256};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};

use crate::{build_plan::EvaluationPlan, cache, constants::ROUTE_GRID_PPM};

use super::execute_transaction::{ExecuteTransactionRequest, execute_transaction};

pub struct ExecutePlanRequest {
    pub plan: PathBuf, // вот это основной аргумент : сам план 
    pub output_dir: PathBuf, // сохраняем результат в /results
    pub rpc_url: String,
    pub pool_manager: Address,
    pub state_view: Address,
    pub quoter: Address,
    pub swap_artifact: PathBuf, // путь к компилированному смарт-контракт ReplaySwap.sol 
                                // он создается через forge build 
}

#[derive(Serialize)]
struct EvaluationPlanRunConfig {
    schema_version: u32,
    plan_hash: B256,
    pool_manager: Address,
    state_view: Address,
    quoter: Address,
    route_grid_ppm: [u32; 3], // сетка цен 
}

pub async fn execute_plan(args: ExecutePlanRequest) -> Result<()> {
    let started = Instant::now();
    let plan_bytes = fs::read(&args.plan) // имеет тип Vec<u8> (то есть, массив байтов) 
        .with_context(|| format!("failed to read plan {}", args.plan.display()))?;
    let plan: EvaluationPlan = // прочитать JSON из ссылки на непрерывный участок байтов 
        serde_json::from_slice(&plan_bytes).context("failed to decode evaluation plan")?;
    ensure!(
        !plan.transaction_plans.is_empty(),
        "evaluation plan has no transaction_plans"
    );

    // создаем конфиг исполнения плана транзакций: те адреса, которые используем, и Grid 
    let config = EvaluationPlanRunConfig {
        schema_version: 1,
        plan_hash: keccak256(&plan_bytes),
        pool_manager: args.pool_manager,
        state_view: args.state_view,
        quoter: args.quoter,
        route_grid_ppm: ROUTE_GRID_PPM,
    };
        // сохраняем в config.json 
    let config_json = serde_json::to_value(&config)?;
    let config_path = args.output_dir.join("config.json");

    if let Some(existing_config) = cache::read_json::<Value>(&config_path)? {
        ensure!(
            existing_config == config_json,
            "output_dir already contains results for a different evaluation configuration"
        );
    } else { 
        // если output dir не совпадает с plan path, то записываем plan и в эту новую директорию 
        cache::write_bytes(&args.output_dir.join("plan.json"), &plan_bytes)?; 
        cache::write_json(&config_path, &config)?; // записываем config.json 
    }

    let mut cache_hits = 0;
    let mut total_transaction_elapsed_ms = 0;
    let mut transaction_status_counts = BTreeMap::<String, usize>::new();
    let mut quote_status_counts = BTreeMap::<String, usize>::new();
    let mut positive_quote_count = 0;
    let mut profitable_transaction_count = 0;

    // перебираем все транзакции из плана 
    for (transaction_plan_index, transaction_plan) in plan.transaction_plans.iter().enumerate() {
        let transaction_hash = transaction_plan.proxy_transaction.transaction_hash;
        let output = args // путь к файлу, в который будет записываться результат транзакции 
            .output_dir
            .join("results")
            .join(format!("{transaction_hash}.json"));

        eprintln!(
            "evaluating transaction_plan_index={transaction_plan_index} tx={transaction_hash}"
        ); 
        // исполняем транзакцию 
        let executed = execute_transaction(ExecuteTransactionRequest {
            plan: args.plan.clone(),
            transaction_plan_index,
            rpc_url: args.rpc_url.clone(),
            pool_manager: args.pool_manager,
            state_view: args.state_view,
            quoter: args.quoter,
            swap_artifact: args.swap_artifact.clone(),
            output,
        })
        .await?;

        cache_hits += usize::from(executed.cache_hit);
        let result = executed.value;
        total_transaction_elapsed_ms += result["elapsed_ms"].as_u64()
            .context("transaction result has no elapsed_ms")?;
        let status = result["status"].as_str().unwrap_or("ok");
        *transaction_status_counts.entry(status.to_owned()).or_default() += 1;

        let mut profitable = false;
        if let Some(evaluations) = result["evaluations"].as_array() {
            for evaluation in evaluations {
                let status = evaluation["status"].as_str().context("quote has no status")?;
                *quote_status_counts.entry(status.to_owned()).or_default() += 1;
                if status == "ok" {
                    let profit = evaluation["gross_profit"].as_str()
                        .context("successful quote has no gross_profit")?.parse::<I256>()?;
                    if profit > I256::ZERO {
                        positive_quote_count += 1;
                        profitable = true;
                    }
                }
            }
        }
        profitable_transaction_count += usize::from(profitable);
    }

    let elapsed_ms = started.elapsed().as_millis();
    let summary = json!({
        "plan_hash": config.plan_hash,
        "elapsed_ms": elapsed_ms,
        "total_transaction_elapsed_ms": total_transaction_elapsed_ms,
        "transaction_count": plan.transaction_plans.len(),
        "cached_transaction_count": cache_hits,
        "executed_transaction_count": plan.transaction_plans.len() - cache_hits,
        "transaction_status_counts": transaction_status_counts,
        "route_count": plan.routes.len(),
        "quote_status_counts": quote_status_counts,
        "positive_quote_count": positive_quote_count,
        "profitable_transaction_count": profitable_transaction_count,
    });
    cache::write_json(&args.output_dir.join("results/_summary.json"), &summary)?;

    println!("elapsed_ms={elapsed_ms}");
    println!("elapsed_seconds={:.3}", elapsed_ms as f64 / 1000.0);
    println!("output_dir={}", args.output_dir.display());
    println!("transaction_plans={}", plan.transaction_plans.len());
    Ok(())
}
