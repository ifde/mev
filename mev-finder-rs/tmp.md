source .env

jq -n --arg query '
{
before: pools(
    first: 1000
    block: { number: 26703669 }
    where: {
    token0: "0x2260FAC5E5542a773Aa44fBCfeDf7C193bc2C599"
    token1: "0xcbB7C0000aB88B473b1f5aFd9ef808440eed33Bf"
    hooks: "0x0000000000000000000000000000000000000000"
    volumeUSD_gt: "0"
    }
) {
    id
    volumeUSD
} 

after: pools(
    first: 1000
    block: { number: 26710806 }
    where: {
    token0: "0x2260FAC5E5542a773Aa44fBCfeDf7C193bc2C599"
    token1: "0xcbB7C0000aB88B473b1f5aFd9ef808440eed33Bf"
    hooks: "0x0000000000000000000000000000000000000000"
    volumeUSD_gt: "0"
    }
) {
    id
    fee
    tickSpacing
    liquidity
    volumeUSD
}
}' '{query: $query}' | curl -sS -X POST \
"$THE_GRAPH_SUBGRAPH_URL_V4_ETH_MAINNET" \
-H "Content-Type: application/json" \
-H "Authorization: Bearer $THE_GRAPH_API_KEY" \
--data-binary @- | jq '
    .data as $data
    | [
        $data.after[] as $pool
        | $pool + {
            period_volume_usd: (
              ($pool.volumeUSD | tonumber) -
              ([$data.before[] | select(.id == $pool.id) | .volumeUSD | tonumber][0] // 0)
            )
          }
        | select(.period_volume_usd > 0 and .liquidity != "0")
      ]
    | sort_by(.period_volume_usd)
    | reverse
  '