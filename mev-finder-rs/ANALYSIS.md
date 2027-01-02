### Грамотно подходим к поиску и анализу прокси-пулов. 

1. Найти блок на конкретную дату и время (UTC): 

```bash 
source .env

timestamp=$(date -j -u -f "%Y-%m-%d %H:%M:%S" \
"2026-12-25 12:00:00" +%s)

cast find-block "$timestamp" --rpc-url "$MAINNET_RPC_URL"
``` 

Результат: 26707235 для 25 Декабря 12:00 UTC 

Провалидировать можно не Etherscan : https://etherscan.io/block/26707835 

Заметка: 
- 1 блок = **12 секунд**  
- 300 блоков = 1 час 
- 7200 блоков = 1 сутки 

2. Найти Uniswap V4 прокси пулы по их **объему торгов в диапазоне [from_block, to_block]** (только пулы без хука). Пулы отсортированы по убыванию ликвидности. 

WETH (Wrapped Etherium) = 0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2 

USDC = 0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48 

(тот же запрос в исполняет Rust)  

Это именно за 25 Декабря 2026. 
from_block: 26703669 
to_block: 26710806

```bash 
source .env

jq -n --arg query '
{
before: pools(
    first: 1000
    block: { number: 26703669 }
    where: {
    token0: "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48"
    token1: "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2"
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
    token0: "0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48"
    token1: "0xc02aaa39b223fe8d0a0e5c4f27ead9083c756cc2"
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
``` 

Результат:

```json 
[
  {
    "id": "0x4f88f7c99022eace4740c6898f59ce6a2e798a1e64ce54589720b7153eb224a7",
    "fee": 500,
    "tickSpacing": 10,
    "liquidity": "1462117257264916",
    "volumeUSD": "7739188098.538346629013999307589599",
    "period_volume_usd": 15327.572264671326
  },
  {
    "id": "0x5a5c7cab5f55c7ea020e97d4fa6dd5d99270e56ce76afa61d8cbddec0af92060",
    "fee": 200,
    "tickSpacing": 4,
    "liquidity": "278387125037499",
    "volumeUSD": "28967819.95454383946579111623757899",
    "period_volume_usd": 4842.073107372969
  }
]
``` 

Найденные пулы можно смотреть на сайте Uniswap V4: https://app.uniswap.org/explore/pools/ethereum/0x5a5c7cab5f55c7ea020e97d4fa6dd5d99270e56ce76afa61d8cbddec0af92060 

3. Находим транзакции нашего прокси пула в заданном окне блоков. Тут беру от 12:00 25 Декабря 2026 до примерно 13:00 25 Декабря 2026. И второй пул по объему торгов. 

```bash 
source .env

pool_id=0x5a5c7cab5f55c7ea020e97d4fa6dd5d99270e56ce76afa61d8cbddec0af92060
from_block=26707235
to_block=26707535

cast logs \
--address "$V4_POOL_MANAGER" \
--from-block "$from_block" \
--to-block "$to_block" \
--rpc-url "$MAINNET_RPC_URL" \
--json \
"$(cast keccak 'Swap(bytes32,address,int128,int128,uint160,uint128,int24,uint24)')" \
"$pool_id" | jq '{
    pool_ids: (map(.topics[1]) | unique),
    total_swaps: length,
    unique_transactions: (map(.transactionHash) | unique | length),
    eligible_transactions: (
    group_by(.transactionHash) | map(select(length == 1)) | length
    ),
    eligible_blocks: (
    group_by(.transactionHash)
    | map(select(length == 1) | .[0].blockNumber)
    | unique | length
    )
}'
```

Результат второго по объему торгов пула (и второму по ликвидности): 

```json   
{
  "pool_ids": [
    "0x5a5c7cab5f55c7ea020e97d4fa6dd5d99270e56ce76afa61d8cbddec0af92060"
  ],
  "total_swaps": 31, // количество всех свопов 
  "unique_transactions": 31, // количество транзакций (в одной транзакции может быть несколько свопов) 
  "eligible_transactions": 31, // количество транзакций, которые содержат только один своп в прокси пуле (мы рассматриваем только такие, потому что именно транзакция хранит amount_in и один zero_for_one, и мы по этим данным хотим сделать один своп)  
  "eligible_blocks": 29 // количество блоков, в которых есть такой транзакции (мы берем по одной транзакции на каждый блок, чтобы не восстанавливать состояние блокчейна) 
}
``` 

Результат первого по объему торгов (и первого по ликвидности):  

```json 
{
  "pool_ids": [
    "0x4f88f7c99022eace4740c6898f59ce6a2e798a1e64ce54589720b7153eb224a7"
  ],
  "total_swaps": 13,
  "unique_transactions": 13,
  "eligible_transactions": 13,
  "eligible_blocks": 13
}
``` 

4. Находим референс пулы (через которые совершать свопы). Используем команду уже нашего инструмента 

Тоже смотрим за полный день 25 Декабря. 
from_block: 26703669 
to_block: 26710806

(эта команда вспомогательная, и она в том числе и найдет сама прокси пул) 
```bash  
cargo run -- find-reference-pools \
    --token-a 0xA0b86991c6218b36c1d19d4a2e9eb0ce3606eb48 \
    --token-b 0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2 \
    --from-block 26703669 \
    --to-block 26710806
```

Результат: 

```bash 
proxy_pool_id=0x4f88f7c99022eace4740c6898f59ce6a2e798a1e64ce54589720b7153eb224a7
proxy_pool_cache_hit=false
reference_pools_cache_hit=false
reference_pools_discovered=6
reference_pools_validated=6 # исключаем прокси пул, исключаем пулы с нулевой ликвидностью 
rank=1 pool_id=0xe500210c7ea6bfd9f69dce044b09ef384ec2b34832f132baec3b418208e3a657 fee=8388608 tick_spacing=10 sqrt_price_x96=1988065686469969394811698734052682 tick=202616 active_liquidity=2152877818094678
            tvl_usd=553398.3948305571380347332193327733 tx_count=1385255 volume_usd=51758.537698147216926730197182000000000000
rank=2 pool_id=0x5a5c7cab5f55c7ea020e97d4fa6dd5d99270e56ce76afa61d8cbddec0af92060 fee=200 tick_spacing=4 sqrt_price_x96=1987013577044812200013809498756098 tick=202606 active_liquidity=278387125037499
            tvl_usd=-7390156138307.874798681307610669539 tx_count=243797 volume_usd=4842.073107372779002169551957600000000000
rank=3 pool_id=0xce6f5d53bde0b45650e52bf32b728e7e0cfac44375fa88c8ff9f58d22e7cd963 fee=500 tick_spacing=10 sqrt_price_x96=1987463835008455447991316637744968 tick=202610 active_liquidity=64375832620247
            tvl_usd=2169.472116965206233804990678535975 tx_count=1454 volume_usd=188.687433118141443942219596832744000000
rank=4 pool_id=0xd181d9741befc6a241832f51de1554a3634b75f3b2ec5d73daa8e6da2e957f35 fee=8388608 tick_spacing=10 sqrt_price_x96=1984471659056240656959633341198634 tick=202580 active_liquidity=79489918410278
            tvl_usd=70140.58556785660687494477909915051 tx_count=7994 volume_usd=125.481165293130201578846051113400000000
rank=5 pool_id=0x44bff8629c90c051ceb7cc3f35bb812f359577418d3f613f879960a0d0ff4b89 fee=500 tick_spacing=10 sqrt_price_x96=1986636989348551179891933698057294 tick=202602 active_liquidity=14261885617419
            tvl_usd=33.67566972947018511405564949319003 tx_count=665 volume_usd=39.724675970154271626795077234827000000
rank=6 pool_id=0x50e1db04a00f99d8141db5d05285f3e34457ecb237a130d8407382e09970e2a5 fee=8388608 tick_spacing=1sqrt_price_x96=1989270348710363476274930622342354 tick=202629 active_liquidity=12364848460572
            tvl_usd=1120.098372414387919115782166606672 tx_count=6574 volume_usd=19.427623158127918978307516530000000000
``` 

5. Теперь можно 

1) Взять прокси пул 

2) Найти referece пулы и построить план проверки транзакций на диапазоне блоков 

3) Проверить прибыльность маршрутов на прокси транзакциях + отобрать топ 5 прибыльных маршрутов 

4) Запустить бектест на последующем диапазоне блоков 

##### 1. Прокси пулы 

Берем для примера (25 Декабря 2026):  

**proxy_pool_id**=0x4f88f7c99022eace4740c6898f59ce6a2e798a1e64ce54589720b7153eb224a7 (топ по ликвидности и объему торгов за 25 Декабря 2026) 

**Калибровка маршрутов** — блоки 26707235-26707535 (12:00 - 13:00 UTC 25 Декабря 2026)
**Бэктест** — блоки 26707535–26707835 (13:00 - 14:00 UTC 25 Декабря 2026)



##### 2. Найти reference-пулы и построить план 

`echo "$run_dir"` - посмотреть текущее значение переменной run_dir 

```bash
run_dir=runs/dec-25-2026

cargo run -- build-plan \
--token-a 0xA0b86991c6218b36c1d19d4a2e9eb0ce3606eb48 \
--token-b 0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2 \
--proxy-pool-id 0x4f88f7c99022eace4740c6898f59ce6a2e798a1e64ce54589720b7153eb224a7 \
--from-block 26707235 \
--to-block 26707535 \
--max-reference-pools-per-pair 16 \
--max-proxy-transactions 30 \
--output "$run_dir/plan.json" 
``` 

Можно еще передать параметр `--intermediate_tokens`  
Пример: `--intermediate-tokens 0xdAC17F958D2ee523a2206206994597C13D831ec7` для USDT. 

Создается config.json и plan.json в папке `runs/dec-25-2026` 
Rust отбирает до 30 подходящих транзакций, максимум одну на блок, и сохраняет их в plan.json. 

##### 3. Проверить прибыльность маршрутов

```bash
cargo run -- execute-plan \
--plan "$run_dir/plan.json" \
--output-dir "$run_dir" 
```

создается папка `runs/dec-25-2026/results`, где по одному json файлу на каждую прокси транзакцию, которая используется в калибровке.  

##### 4. Отобрать до 5 прибыльных маршрутов

```bash 
cargo run -- select-routes \
--run-dir "$run_dir" 
``` 

Создается папка `runs/dec-25-2026/selected-routes.json` 


##### 5. Запустить бэктест

(тут start_block определятся автоматически как `analysis_block + 1`, то есть `to_block + 1` из $run_dir/plan.json)
``` bash
cargo run -- backtest \
--run-dir "$run_dir" \
--end-block 26707835 \
--max-transactions 60 \
--route-limit 1 \
--amount-mode fixed \
--zero-internalization-fee \
--baseline-fee 300 \
--target-fee 300 
``` 

Есть еще режим proportional. 
route-limit можно поставить 5 
--zero-internalization-fee для обнуление НАШЕЙ комиссии 
В самом начале еще можно задать в команде `build-plan` параметр --intermediate-tokens - это тоже поменяем картину. 

создается папка `runs/dec-25-2026/backtests/[директория бектеста]`, где по одному json файлу на каждую прокси транзакцию, которая используется в бектесте.  

##### 6. Получить результаты бектеста 

Результаты для первого по ликвидности пула 0x4f88f7c99022eace4740c6898f59ce6a2e798a1e64ce54589720b7153eb224a7 
(*двухпуловые циклы, режим fixed, route limit 1, no zero internalization fee*) 
```bash 
cargo run -- show-backtest \
    --backtest-dir runs/dec-25-2026/backtests/fixed-routes-1-through-26707835-run-01
``` 

Довольно неплохо! Снизили IL на 0.3 USDC (15%), но в основном за счет комиссий 
```json 
{
  "run_directory": "runs/dec-25-2026",
  "backtest_directory": "runs/dec-25-2026/backtests/fixed-routes-1-through-26707835-run-01",
  "calibration_window": {
    "from_block": 26707235,
    "from_utc": "2026-12-25 11:59:59",
    "to_block": 26707535,
    "to_utc": "2026-12-25 13:00:47"
  },
  "max_calibration_transactions": 30,
  "calibration_transactions": 13,
  "token_a": "USDC (0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48)",
  "token_b": "WETH (0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2)",
  "proxy_pool_id": "0x4f88f7c99022eace4740c6898f59ce6a2e798a1e64ce54589720b7153eb224a7",
  "intermediate_tokens": [],
  "backtest_window": {
    "from_block": 26707536,
    "from_utc": "2026-12-25T13:00:59Z",
    "to_block": 26707835,
    "to_utc": "2026-12-25T14:01:11Z"
  },
  "backtest_route_limit": 1,
  "Режим": "fixed",
  "baseline_fee_ppm": 300,
  "target_fee_ppm": 300,
  "zero_internalization_fee": false,
  "Режим": "fixed",
  "Арбитражей": "10 из 27", // арбитраж на конкретном прокси свопе может не исполниться, Router не сумел исполнить маршрут (revert) или сумел исполнить, что amount_in > amount_out 
  "MEV начислено LP": "0.000102 USDC", // по ценам после каждого свопа 
  "Комиссий начислено LP": "0.303768 USDC", // по ценам после каждого свопа 
  "Доп. газ отправителей": "0.826349 USDC", // по ценам после каждого свопа 
  "MEV − доп. газ": "-0.826247 USDC",
  "hold": "116548.925536 USDC", // стоимость при держании в кошельке 
  "principal": "116546.982587 USDC", // стоимость в конце (без учета комиссий и MEV)
  "lp_value": "116547.285632 USDC", // стоимость в конце (с учетом комиссий и MEV)
  "IL = principal - hold": "-1.942949 USDC", // protected.principal_usdc_raw - protected.hold_usdc_raw 
  "IL (%) = (principal - hold) / hold": "-0.00166707%",
  "Снижение IL за счёт комиссий и MEV": "0.303045 USDC", // protected.lp_value_usdc_raw - protected.principal_usdc_raw  (по ценам на конце бектеста) 
  "Снижение IL по сравнению с baseline": "0.000258 USDC", // считаем относительно бейзлайн пула protected.lp_value_usdc_raw  − baseline.lp_value_usdc_raw 
  "Улучшение итогового результата относительно baseline (%)": "0.01573015%", // (protected.lp_value_usdc_raw  − baseline.lp_value_usdc_raw) / (baseline.lp_value_usdc_raw - baseline.hold_usdc_raw). По сути это снижение IL по сравнению с baseline поделить на final IL бейзлайна 
  "final IL": "-1.639904 USDC", // // protected.lp_value_usdc_raw - protected.hold_usdc_raw 
  "final IL (%) = (lp_value - hold) / hold": "-0.00140705%" 
}
``` 

Результаты для  второго по ликвидности пула (0x5a5c7cab5f55c7ea020e97d4fa6dd5d99270e56ce76afa61d8cbddec0af92060) за ту же дату 25 Декабря 2026.  
(*аналогично двухпуловые циклы, режим fixed, route limit 1, no zero internalization fee*)

```bash 
cargo run -- show-backtest \
    --backtest-dir runs/dec-25-2026-second/backtests/fixed-routes-1-through-26707835-run-01
``` 

Тут у нас снижение IL на 0.00566942% 

```json  
{
  "run_directory": "runs/dec-25-2026-second",
  "backtest_directory": "runs/dec-25-2026-second/backtests/fixed-routes-1-through-26707835-run-01",
  "calibration_window": {
    "from_block": 26707235,
    "from_utc": "2026-12-25 11:59:59",
    "to_block": 26707535,
    "to_utc": "2026-12-25 13:00:47"
  },
  "max_calibration_transactions": 30,
  "calibration_transactions": 29,
  "token_a": "USDC (0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48)",
  "token_b": "WETH (0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2)",
  "proxy_pool_id": "0x5a5c7cab5f55c7ea020e97d4fa6dd5d99270e56ce76afa61d8cbddec0af92060",
  "intermediate_tokens": [],
  "selected_route_limit": 5,
  "selected_route_count": 4,
  "backtest_window": {
    "from_block": 26707536,
    "from_utc": "2026-12-25 13:00:59",
    "to_block": 26707835,
    "to_utc": "2026-12-25 14:01:11"
  },
  "max_backtest_transactions": 60,
  "backtest_transactions": 22,
  "backtest_route_limit": 1,
  "Режим": "fixed",
  "baseline_fee_ppm": 300,
  "target_fee_ppm": 300,
  "zero_internalization_fee": false,
  "Арбитражей": "7 из 22",
  "MEV начислено LP": "0.000063 USDC",
  "Комиссий начислено LP": "0.147645 USDC",
  "Доп. газ отправителей": "0.515316 USDC",
  "MEV − доп. газ": "-0.515253 USDC",
  "hold": "85919.032015 USDC",
  "principal": "85917.438865 USDC",
  "lp_value": "85917.585742 USDC",
  "IL = principal - hold": "-1.593150 USDC",
  "IL (%) = (principal - hold) / hold": "-0.00185425%",
  "Снижение IL за счёт комиссий и MEV": "0.146877 USDC",
  "Снижение IL по сравнению с baseline": "0.000082 USDC",
  "Улучшение итогового результата относительно baseline (%)": "0.00566942%",
  "final IL = lp_value - hold": "-1.446273 USDC",
  "final IL (%) = (lp_value - hold) / hold": "-0.00168330%"
}
``` 

Результаты для  второго по ликвидности пула (0x5a5c7cab5f55c7ea020e97d4fa6dd5d99270e56ce76afa61d8cbddec0af92060) за ту же дату 25 Декабря 2026.  
(*теперь: двухпуловые циклы, режим proportional, route limit 4,zero internalization fee*) 

В этом случае 

```json  
{
  "run_directory": "runs/dec-25-2026-second",
  "backtest_directory": "runs/dec-25-2026-second/backtests/proportional-zero-internalization-fee-routes-4-through-26707835-run-01",
  "calibration_window": {
    "from_block": 26707235,
    "from_utc": "2026-12-25 11:59:59",
    "to_block": 26707535,
    "to_utc": "2026-12-25 13:00:47"
  },
  "max_calibration_transactions": 30,
  "calibration_transactions": 29,
  "token_a": "USDC (0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48)",
  "token_b": "WETH (0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2)",
  "proxy_pool_id": "0x5a5c7cab5f55c7ea020e97d4fa6dd5d99270e56ce76afa61d8cbddec0af92060",
  "intermediate_tokens": [],
  "selected_route_limit": 5,
  "selected_route_count": 4,
  "backtest_window": {
    "from_block": 26707536,
    "from_utc": "2026-12-25 13:00:59",
    "to_block": 26707835,
    "to_utc": "2026-12-25 14:01:11"
  },
  "max_backtest_transactions": 60,
  "backtest_transactions": 22,
  "backtest_route_limit": 4,
  "Режим": "proportional",
  "baseline_fee_ppm": 300,
  "target_fee_ppm": 300,
  "zero_internalization_fee": true,
  "Арбитражей": "10 из 22",
  "MEV начислено LP": "0.000121 USDC",
  "Комиссий начислено LP": "0.147631 USDC",
  "Доп. газ отправителей": "1.588701 USDC",
  "MEV − доп. газ": "-1.588580 USDC",
  "hold": "85919.032015 USDC",
  "principal": "85917.438864 USDC",
  "lp_value": "85917.585785 USDC",
  "IL = principal - hold": "-1.593151 USDC",
  "IL (%) = (principal - hold) / hold": "-0.00185425%",
  "Снижение IL за счёт комиссий и MEV": "0.146921 USDC",
  "Снижение IL по сравнению с baseline": "0.000125 USDC",
  "Улучшение итогового результата относительно baseline (%)": "0.00864241%",
  "final IL = lp_value - hold": "-1.446230 USDC",
  "final IL (%) = (lp_value - hold) / hold": "-0.00168325%"
}
```


Дальнейшие тесты: 
- На том же пуле трехпуловые циклы. Определяем, как стратегия эффективна для данного пула 
- Взять прокси пул с другой парой токенов. Временное окно то же. Определяем, какая там самая эффективная стратегия. 
- Потом сравниваем два пула на этом окне между собой : какой эффективнее? И различаются ли стратегии? 

Добавляем возможость в команду `backtest` указать свой start_block ?  

Брать цены из Chainlink, плюс нужны аккауты финансирования токенов для калибровки и бектеста. 
Chainlink это будет отдельный Rust модуль, к которому другие модули обращаются для получения цен. 
По сути это нужно только для оценки IL, LP, MEV и стоимость газа при бектесте. 
Как будто хардкод холеров это приемлемый вариат, если через deal(token, recipient, amount) рабоать сложнее.
Но вопрос есть ли в Chainlink USD цены для наших популярных DEX токенов (скорее всего, должны быть) 



