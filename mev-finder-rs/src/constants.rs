// ==============================
// КОНСТАНТЫ
// ==============================

// для модуля proxy_transactions.rs
pub const MAX_LOG_BLOCKS: u64 = 10_000; // максимально возможное число блоков, которое достаем за один раз из eth_getLogs
pub const MAX_PROXY_TRANSACTIONS: usize = 100; // сколько внешних транзакций передаём в Foundry

// сколько максимально пулов ищем, через которые будем делать свопы
pub const MAX_REFERENCE_POOL_CANDIDATES: usize = 16;
pub const MAX_PROXY_POOL_CANDIDATES: usize = 16;

// Максимальный размер страницы Subgraph и точность объёма торгов в USD.
pub const SUBGRAPH_PAGE_SIZE: usize = 1000;
pub const USD_VOLUME_DECIMALS: u8 = 36;

// Максимальное число маршрутов, которые сохраняет select-routes.
pub const SELECTED_ROUTE_LIMIT: usize = 5;

// 0.001%, 0.005%, 0.01% от входной суммы proxy-swap.
pub const ROUTE_GRID_PPM: [u32; 3] = [10, 50, 100];

// Повторяем текущую proxy-транзакцию при rate limit RPC.
pub const RPC_RATE_LIMIT_RETRIES: usize = 5;
pub const RPC_RATE_LIMIT_RETRY_DELAY_SECS: u64 = 30;
