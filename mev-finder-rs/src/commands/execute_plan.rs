use anyhow::Result;

use crate::{
    cli::ExecutePlanArgs,
    execution::execute_plan::{ExecutePlanRequest, execute_plan},
};

// CLI-обёртка: переводит аргументы команды в запрос модуля evaluation.
pub async fn run(args: ExecutePlanArgs) -> Result<()> {
    execute_plan(ExecutePlanRequest {
        plan: args.plan,
        output_dir: args.output_dir,
        rpc_url: args.rpc_url,
        pool_manager: args.pool_manager,
        state_view: args.state_view,
        quoter: args.quoter,
        swap_artifact: args.swap_artifact,
    })
    .await
}
