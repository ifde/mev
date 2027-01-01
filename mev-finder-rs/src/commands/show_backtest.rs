use anyhow::Result;

use crate::{backtest_report::show_backtest, cli::ShowBacktestArgs};

pub async fn run(args: ShowBacktestArgs) -> Result<()> { 
    // deref() преобразует Option<String> в Option<&str> - мы хотим Option, внутри которого лежит ссылка на строку 
    // &args.backtest_dir имеет тип &PathBuf. Автоматически умеет преобразовываться в &Path. 
    show_backtest(&args.backtest_dir, args.rpc_url.as_deref()).await
}
