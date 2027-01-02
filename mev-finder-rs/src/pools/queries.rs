// ==============================
// GraphQL-запросы, относящиеся только к Uniswap v4-пулам.
// Вызывающий модуль выбирает, какой запрос передать discovery.
// ==============================

// Для proxy-пулов ищем только пулы без hook. limit = 1000 пулов 
// Сортируем по id, чтобы не повторять запросы к уже найденным пулам 
pub const FIND_PROXY_POOL_CANDIDATES: &str = r#"
query FindPoolsForTokens($token0: String!, $token1: String!, $hooks: String!, $limit: Int!, $block: Int!, $cursor: ID!) {
pools(
    first: $limit
    block: { number: $block }
    where: {
    token0: $token0
    token1: $token1
    hooks: $hooks
    id_gt: $cursor
    volumeUSD_gt: "0"
    }
    orderBy: id
    orderDirection: asc
) {
    id
    token0 { id }
    token1 { id }
    fee
    tickSpacing
    hooks
    liquidity
    totalValueLockedUSD
    txCount
    volumeUSD
}
}
"#;

// Для reference-пулов не ограничиваем адрес hook.
// StateView проверяет ликвидность на analysis_block.
pub const FIND_REFERENCE_POOL_CANDIDATES: &str = r#"
query FindPoolsForTokens($token0: String!, $token1: String!, $limit: Int!, $block: Int!, $cursor: ID!) {
pools(
    first: $limit
    block: { number: $block }
    where: {
    token0: $token0
    token1: $token1
    id_gt: $cursor
    volumeUSD_gt: "0"
    }
    orderBy: id
    orderDirection: asc
) {
    id
    token0 { id }
    token1 { id }
    fee
    tickSpacing
    hooks
    liquidity
    totalValueLockedUSD
    txCount
    volumeUSD
}
}
"#;
