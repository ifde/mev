use anyhow::{Context, Result};

use crate::{
    build_plan::{BuildPlanRequest, build_plan},
    cache,
    constants::MAX_PROXY_POOL_CANDIDATES,
    cli::BuildPlanArgs,
};

pub async fn run(args: BuildPlanArgs) -> Result<()> {
    let plan = build_plan(BuildPlanRequest {
        subgraph_url: args.subgraph_url,
        api_key: args.api_key,
        rpc_url: args.rpc_url,
        expected_chain_id: 1,
        pool_manager: args.pool_manager,
        state_view: args.state_view,
        analysis_block: args.to_block,
        token_a: args.token_a,
        token_b: args.token_b,
        proxy_pool_id: args.proxy_pool_id,
        intermediate_tokens: args.intermediate_tokens,
        from_block: args.from_block,
        to_block: args.to_block,
        max_transactions: args.max_proxy_transactions,
        max_proxy_pool_candidates: MAX_PROXY_POOL_CANDIDATES,
        max_reference_pool_candidates: args.max_reference_pools_per_pair,
    })
    .await?;

    cache::write_json(std::path::Path::new(&args.output), &plan)
        .with_context(|| format!("failed to write {}", args.output))?;

    println!("output={}", args.output);
    println!("routes={}", plan.routes.len());
    println!("transaction_plans={}", plan.transaction_plans.len());
    println!(
        "route_evaluations={}",
        plan.transaction_plans
            .iter()
            .map(|plan| plan.route_evaluations.len())
            .sum::<usize>(),
    );

    Ok(())
}
