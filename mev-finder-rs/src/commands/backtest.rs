use anyhow::Result;

use crate::{backtest, cli::BacktestArgs};

pub async fn run(args: BacktestArgs) -> Result<()> {
    backtest::run(args).await
}
