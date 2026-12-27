# Архитектура mev-finder-rs

## 1. Точка входа

`src/main.rs` загружает `.env`, разбирает CLI и вызывает один файл из `src/commands/`.

`src/cli.rs` содержит только описание аргументов CLI и имена команд. 

Все константы лежат в `/mev-finder-rs/src/constants.rs`. 

## 2. Поиск маршрутов и создание плана 

Находит прокси пул, референс пулы, MEV маршруты 
Возвращает все потенциальные MEV маршруты. 

Команда:

```bash 
run_dir=runs/5a5c-usdt-26359600

cargo run -- build-plan \
--token-a 0xA0b86991c6218b36c1d19d4a2e9eb0ce3606eb48 \
--token-b 0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2 \
--proxy-pool-id 0x5a5c7cab5f55c7ea020e97d4fa6dd5d99270e56ceafa61d8cbddec0af92060 \
--intermediate-tokens 0xdAC17F958D2ee523a2206206994597C13D831ec7 \
--max-reference-pools-per-pair 3 \
--from-block 26356601 \
--to-block 26359600 \
--max-proxy-transactions 30 \
--output "$run_dir/plan.json"
```  

`--analysis-block` по умолчанию равен `--to-block`

Вызовы: 
``` 
->  commands/build-plan.rs::run 
->      build_plan.rs::build_plan
```

Функция `build_plan()` создаёт структуру `EvaluationPlan` в памяти. 

1. find_proxy_pool (`find_proxy_pool.rs`) — выбирает hookless v4 proxy-pool. Сейчас отбирается прокси пул с **максимальным объемом торгов в диапазоне [from_block, to_block]** и без подключенного хука. 

Ключ хеша для даннной функции: 
```rust 
let cache_request = (
    request.state_view,
    request.analysis_block,
    request.from_block,
    request.to_block,
    currency0,
    currency1,
    request.proxy_pool_id,
    request.max_candidates,
);
``` 

На всякий случай:  ликвидность это (насколько "много" токенов лежит внутри пула). Чем больше L, тем меньше один своп сдвигает цену. 
`x * y = L^2 = K`, где L это и есть ликвидность 
whitepaper: https://app.uniswap.org/whitepaper-v3.pdf#page=2 


2. find_validated_reference_pools (`find_reference_pools.rs`) — находит и проверяет reference-пулы. Под капотом использует `pools/discovery.rs` - общий поиск пулов по двум токенам через Subgraph. Тоже отбираем топ пулов **по объему торгов**. При этом референ пулы **могут иметь хуки**  

Максимальное количество пулов по умолчанию задано через константу в `constants.rs`: 

```rust 
pub const MAX_REFERENCE_POOL_CANDIDATES: usize = 16;
```

Валидация: исключаем прокси пул, исключаем пулы с нулевой ликвидностью, проверяем PoolId (вычисляем его из currency0, currency1, fee, tickSpacing, hooks и сравниваем с полученным из Subgraph) 

Ключ хеша для даннной функции: 
```rust 
let cache_request = (
    request.state_view,
    request.analysis_block,
    request.from_block,
    request.to_block,
    request.proxy_pool,
    request.max_reference_pools,
);
``` 

3. load_proxy_transactions (`find_proxy_transactions.rs`) — загружает и выбирает proxy-transactions. Период блоков задается при вызове build-plan. 
4. `route.rs` строит циклы из двух пулов `A -> B -> A`. Если в `--intermediate-tokens` заданы адреса, добавляет циклы вида `A -> B -> T -> A` и обратное направление для каждого указанного токена `T`. Флаг `--max-reference-pools-per-pair` ограничивает число пулов для каждой пары токенов(переопределяет константу MAX_REFERENCE_POOL_CANDIDATES). Активную ликвидность кандидатов проверяем на `analysis_block`. Если у нас задан один токен T, то число найденных маршрутов будет равно n (пулы B/T) x m (пулы T/A) x 4 (прямой / обратный x стартовый токен A / стартовый токен B). Плюс число двухпуловых маршрутов. 
5. build_route_evaluations (внутри этого же модуля `build_plan.rs`) - оставляет только потенциально прибыльные маршруты (например, если своп A -> B, то он уменьшил цену токена A и есть смысл только его купить, то есть сделать своп B -> A). 
6. => вернуть EvaluationPlan 

Результат выполнения сохраняется в путь из `--output`, обычно:

```text
runs/<run_id>/plan.json
``` 

## 3. Исполнение плана 

Команда:

```bash 
cargo run -- execute-plan \
--plan "$run_dir/plan.json" \
--output-dir "$run_dir" \
--swap-artifact ../mev-foundry/out/ReplaySwap.sol/ReplaySwap.json
```

Вызовы:

```text
main.rs
->  commands/execute_plan.rs::run
->  execution/execute_plan.rs::execute_plan
-> execution/execute_transaction.rs::execute_transaction для каждой transaction plan
```

`execution/execute_plan.rs` читает созданный ранее `plan.json`. 

Он создаёт или возвращает существующий:

```text
runs/<run_id>/config.json
runs/<run_id>/plan.json
runs/<run_id>/results/
``` 

В папке `results/` каждый JSON файл - это проверка всех маршрутов для каждой транзакции. 

Транзакции пока исполняются последовательно (не параллельно), потому что Anvil использует один порт `8546`. 

Фактически, исполнение плана означает, что мы для каждой прокси-транзакции исполнили каждый маршрут и посмотрели, сколько MEV получили. Далее можно усреднить для каждого маршрута полученный MEV и отобрать топ 5 маршрутов. 

## 4. Исполнение одной транзакции из плана 

Команда:

```text
execute-transaction
```

Вызовы:

```text
main.rs
→ commands/execute_transaction.rs::run
→ execution/execute_transaction.rs::execute_transaction
```

`execute_transaction`:

1. Читает `plan.json` и берёт `transaction_plans[transaction_plan_index]`
2. Создаёт Anvil fork на `proxy_transaction.block_number - 1` (B - 1)
3. На форке настроенный холдер ERC-20 переводит точный `amount_in` тестовому аккаунту Anvil. Тестовый аккаунт делает `approve` для `ReplaySwap` и запускает один прокси-своп. Исходный `transaction.from` хранится в записи исторической транзакции. Для неподдерживаемого токена или недостаточного баланса холдера создаётся skip-результат.
4. Важно: Байткод смарт-контракта `ReplaySwap` должен быть уже скомпилирован. Это можно сделать через Foundry. А наша функция просто читает путь к этому байткоду. 
4. Для каждого назначенного маршрута вызывает `V4Quoter` на локальном Anvil
5. Сохраняет один файл: 

```text
runs/<run_id>/results/<proxy_transaction_hash>.json
```

## 5. Выбрать топ маршрутов 

Команда:

```text
select-routes
```

Вызовы:

```text
main.rs
-> commands/select-routes.rs::run
-> /select-routes.rs::select_routes
``` 

Отбирает top-5 маршрутов из уже готовых результатов Anvil. 
Алгоритм: 
- Для каждого маршрута находим максимальный gross profit среди всех транзакций  
- Берем топ 5 маршрутов по gross profit 
- Для каждого маршрута сохраняем `grid_ppm` - именно столько будет испольнять MEV Internalization Hook. 
slippage транзакции, earned (% of input) тут нам не так нужны. 

Результат сохряняет в  

```text
runs/<run_id>/selected-routes.json
``` 

Что сохраняем для каждого маршрута: 
- route_id и route — ID маршрута, стартовый токен и последовательность пулов. 
- source_proxy_transaction — исторический своп, на котором маршрут показал максимальную положительную прибыль. 
- grid_ppm — доля исходной суммы, на которой нашли этот результат (Если пользователь обменял A -> B, то прямой арбитражный маршрут начинается с B -> A в прокси-пуле. Тогда amount_in = amount_B_out × grid_ppm / 1_000_000). 
- amount_in и amount_out — вход и выход в минимальных единицах стартового токена. 
- gross_profit — разница amount_out − amount_in до вычета газа 
- quoter_gas_estimate — оценка газа через V4Quoter

## 6. Сделать бектест 

Команда:

```shell 
cargo run -- backtest \
    --run-dir runs/b9fd-26280550-26290549 \
    --end-block 26300549 \
    --route-limit 2 \
    --baseline-fee 300 \
    --target-fee 300
```

Вызовы:

```text
main.rs 
-> commands/backtest.rs::run 
-> /backtest.rs::run
``` 

Запускает бектест. 
1. На вход принимает параметры: блоки бектеста (до end_block), сколько прогонять транзакций прокси пула, различные параметры MEV-роутера (сколько маршрутов проверять, лимит газа на проверку) и параметры деплоя таргет пула (ликвидность, тики), бейзлайн комиссия (отдельно для бейзлайн и protected пулов - указываем в ppm, то есть 300 ppm = 300 / 1_000_000). 
2. Создает папку `runs/<run_id>/backtest/backtest_ts` и туда сохраняет входные параметры в виде файла `inputs.abi` 
3. Сам находит все прокси транзакции через RPC. Это лежит в `config.json`.  
4. Потом запускает `forge test HistoricalILBacktest.t.sol`. Это тестирующий смарт-контракт на Foundry парсит входные параметры из файла `inputs.abi`, деплоит `InternalizationHook.sol` и `InternalizationRouter.sol` и запускает бектест (сначала для бейзлайн пула без интернализации, потом для protected пула с интернализацией). Результат сохраняется в файлы: `/backtest_ts/baseline.json` - все свопы бейзлайн таргет пула, `/backtest_ts/protected.json` - все свопы прокси пула, `valuation.json` - конечные состояния пулов (IL, сколько получили за комиссии, сколько получили MEV, сколько GAS использовали). 
5. Дополнение: при деплое происходит три процесса: 
    - Деплом роутер 
    - Создаем правильные флаги хуков, на основе этог делаем адрес для хука и деплоим хук на этот адрес. (передавая в конструктор наш роутер). Флаги зависят от параметров бектеста (какую мы логику хотим от хука - делать ли `zero_internalizetion_fee`, например). 
    - Делаем PoolId с указание адреса нашего хука и регистрируем пул через poolManager.initialize() 
6. В конце пишется краткий файлик `/backtest_ts/summary` с общим временем бектеста и количеством исполненных транзакций.  


####  Как работает Initialize для пула ликвидности

Вызов `PoolManager.initialize(PoolKey, sqrtPriceX96)` создаёт состояние пула в общем `PoolManager`. Он не вносит токены и не создаёт ликвидность, а только фиксирует стартовую цену и начальный tick.

Событие `Initialize` содержит `PoolId`, `currency0`, `currency1`, `fee`, `tickSpacing`, адрес `hooks`, `sqrtPriceX96` и начальный `tick`. По этим полям можно восстановить `PoolKey` и проверить `PoolId`. 

Про тики: 

tickSpacing = 1 означает: при каждом изменении цены на 0.01% будет включаться / выключаться ликвидность позиций (если через этот тик проходит граница позиции) => тратим больше газа на это, зато range ликвидности можно задавать более точно. Подходит для stable-coins.   
tickSpacing = 60 означает: меньше точность размещения ликвидности, но и меньше потенциальных пересечений границ тиков => меньше gas swap. 
Документация [Uniswap V4](https://developers.uniswap.org/docs/get-started/concepts/liquidity-providers/concentrated-liquidity)

#### Как дальше в этом пуле создается **позиция ликвидности**

Отдельной операции `createPosition` в v4 нет. Позиция неявно появляется при первом вызове `modifyLiquidity` с `liquidityDelta > 0`.

Внутри `PoolManager.unlock` вызываем `modifyLiquidity(PoolKey, ModifyLiquidityParams, hookData)`. В `ModifyLiquidityParams` передаём `tickLower`, `tickUpper`, положительный `liquidityDelta` и `salt`. 

Если диапазон тиков содержит текущую цену, PoolManager рассчитывает, сколько каждого токена нужно добавить токенов, чтобы цена не изменилась. 
Если диапазон целиком выше или ниже текущей цены, нужен только один токен 

ИЗМЕНЕНИЕ ЛИКВИДНОСТИ НЕ ДВИГАЕТ ЦЕНУ. Цену двигает только Swap. 

Позиция однозначно определяется `PoolId`, адресом владельца, диапазоном `[tickLower, tickUpper]` и `salt`. После вызова нужно оплатить дельты токенов через `settle`.

#### Добавление ликвидности

Для увеличения существующей позиции снова вызываем `modifyLiquidity` с теми же `PoolKey`, `tickLower`, `tickUpper` и `salt`, но с новым положительным `liquidityDelta`.

Другой диапазон или другой `salt` создаёт другую позицию, а не увеличивает прежнюю. Если текущая цена вне `[tickLower, tickUpper]`, добавленные токены остаются в позиции, но не участвуют в свопах до возврата цены в диапазон.

#### Своп: 

Событие `Swap` в Uniswap v4 записывает дельты со стороны пользователя. Отрицательная дельта означает входной токен, положительная — полученный токен.

| Дельты | Направление | `zeroForOne` |
|---|---|---|
| `amount0 < 0`, `amount1 > 0` | `currency0 -> currency1` | `true` |
| `amount0 > 0`, `amount1 < 0` | `currency1 -> currency0` | `false` |

#### Алгоритмы InternalizationHook (и логика его работы): 
0 плоскость (используем ли циклы из 3 пулов): 
- Да, если на самом первом шаге `build_plan` (еще до бектеста) указан параметр `--max-reference-pools-per-pair 3` 
- Нет, если не параметр не указан. Тогда проверяем циклы только из двух пулов (наш и референс с той же парой токенов). 


I плоскость (логика отбора маршрутов): 
- Проверить N маршрутов и выбрать лучший из них. N задается в конфиге запуска бектеста. [*по умолчанию route_limit = 1*] 
- Проверять все маршруты и оставлять самый прибыльный. Так как мы грузим пять маршрутов, то для этого режима можно выбрать route_limit = 5. 
II плоскость (какой amount_in):
- FIXED: Amount_in совпадает с тем, который был при поиске маршрута [*по умолчанию*]
- PROPORTIONAL: Amount_in вычисляется как grid_ppm * (amount_out в прокси транзакции). 
III плоскость (обнуляем ли комисиию): 
- При MEV интернализации для нашего пула оставляем ту же базовую комиссию (например, 300ppm, parts per million). [*по умолчанию*]
- При MEV интернализации делаем НАШУ комиссию 0. Так мы получим больше MEV прибыли. 

Логика Router такая, что если ни один проверенный маршрут не приносит положительную прибыль, то арбитраж не идет. 

#### Логика бектеста: Каждая прокси транзакция выполняется на состоянии предыдущего от нее блока. Состояния блоков так же создаются через RPC URL. 

1. При старте бэктеста (Блок N_0) деплоим наш хук и создаем тарегт-пул с одной позицией ликвидности. Сохряем его байткод из Anvil: `provider.get_code_at(hook_addr)`. 

2. После очередной прокси-транзакцией N_k-1: запоминаем состояние хука через debug_traceTransaction. 

3. На очередной прокси-транзакции N_k: делаем anvil_reset на блок N_k и восстанавливаем состояние хука через anvil_setCode, anvil_setStorageAt. 

4. Исполняем k-ю транзакцию на блоке N_k. 

Конечно, так мы не учитываем те транзакции в блоке, которые могли поменять состояние референс пулов. Также, если в одном блоке было несколько транзакций с прокси пулом (условно, с индексами 7, 12 и 19), то берем только первую транзакцию = 7. Транзакции 12 и 19 пропускаются и никак не учитываются в состоянии таргет-пула. 

То есть наш бектест не способен точно воспроизвести наиличие нашей MEV логики, но этой и окей. Главная задача - сравнить, способен ли MEV снизить IL. 

#### Какие параметры сохраняем от каждой транзакции (исполнении MEV маршрута). Это то, что лежит в файле `protected.jsonl` (с MEV) и `baseline.jsonl` (без MEV). 
- Хеш и блок прокси транзакции 
- target_amount0, target_amount1 - фактические дельты пользовательского свопа в прокси пуле. Например, пользователь отдал WETH (amount1 < 0) и получил 0,005845 USDC (amount0 > 0) 
- swap_fees0, swap_fees1 - комиссии 
- arb_profit_donated и arb_token - вырученный MEV (сам токен и его количество в минимальных единицах)  
- Количество и стоимость газа (сам своп + атомарная интернализация) 
- **mark_sqrt_price_x96** - историческая цена прокси пула на данном блоке (по ней переводим все в USDC). 
- **hold_usdc_raw** - стоимость исходных токенов при держании в кошельке (берем исходный депозит LP и переводим в USDC по цене mark_sqrt_price_x96), **principal_usdc_raw** - стоимость позиции ликвидности (берем состояния после свопа с арбитражем),  **lp_value_usdc_raw** - полная стоимость LP с комиссиями и MEV (к principal добавляем стоимость всех накопленных к этомум моменту комиссий и MEV, которые начисляются через donate). 
- sqrt_price_before - цена таргет пула до свопа, sqrt_price_after_user - цена сразу после свопа, sqrt_price_after - цена после MEV. 
- executed_route_id, executed_amount_in, executed_amount_out - какой арбитражный маршрут исполнился и сколько он потратил и вернул. 

Отсюда можем вычислить slippage (изменение цены в пуле), earned amount (в процентах от amount_in) для дальнейшего постанализа. 

#### Какие параметры есть в `valuation` (файл с результатом): 
- hold_usdc_raw - стоимость токенов при их держании в кошельке 
- principal_usdc_raw - стоимость токенов в пуле (без учета комиссий / MEV) 
- lp_value_usdc_raw = principal_usdc_raw + uniswap fees (в fees записывается как и комисии, так и MEV) 

#### Расчеты: 
1. Сырой IL: principal_usdc_raw − hold_usdc_raw = 3 082 456 − 3 082 457 = -1 usdc raw (если число отрицательное - потери есть, если положительное то IL в принципе нет) 
2. Реальный IL с учетом комиссии и MEV: lp_value_usdc_raw - hold_usdc_raw 
3. На сколько снизили IL за счет комиссий и MEV: `lp_value_usdc_raw - principal_usdc_raw` 
4. Снижение за счет комиссий: `swap_fees0 + swap_fees1`. 
5. Снижение за счет MEV: `arb_donated0 + arb_donated1` (arb = arbitrage). 


## 7. Внешние системы

`src/gateways/` содержит только работу с внешней сетью и ABI:

- `subgraph.rs` — GraphQL-клиент The Graph
- `state_view.rs` — цена, tick и ликвидность v4-пула через `StateView`
- `pool_manager.rs` — `Swap` logs PoolManager
- `quoter.rs` — вызов `V4Quoter`
- `anvil.rs` — запуск локального Anvil fork
- `erc20.rs` — ABI `balanceOf` и `approve`

`src/v4.rs` содержит связанные ABI-типы Uniswap v4: `PoolKey`, `SwapParams`, `ReplaySwap`, события, `IStateView` и `IV4Quoter`.

## 8. Кэш

`src/cache.rs` содержит общий интерфейс:

```text
cache::load_or_compute(component, cache_key, compute)
```

Его используют `find_proxy_pool.rs`, `find_reference_pools.rs` и `find_proxy_transactions.rs`.

Файл компонента:

```text
cache/<component>/<keccak256(cache_key)>.json
```

Еще во время отбора маршрутов результаты каждого прокси-свопа сохраняются в `results/<tx_hash>.json`. То есть, мы не прогоняем заново транзакции, которые уже сделали. 

# Результаты бектеста 

1. Последовательно проверяем 1, 3 и 5 маршрутов. 
```bash
cargo run -- backtest \
    --run-dir runs/b9fd-26280550-26290549 \
    --end-block 26390549 \
    --max-transactions 30 \
    --route-limit 5 \
    --baseline-fee 300 \
    --target-fee 300 
```

1 маршрут: +31,38 USDC к стоимости LP, + 54.67 USDC к MEV, +38,11 USDC к стоимости газа 
3 маршрута: +33,49 USDC к стоимости LP, + 68.10 USDC к MEV,  +68,10 USDC к стоимости газа 
5 маршрутов: +34,23 USDC к стоимости LP, + 157.65 USDC к MEV,  +157,65 USDC к стоимости газа 

2. Сравниваем два режима amount_in: FIXED и PROPORTIONAL 

```bash
for mode in fixed proportional; do
cargo run -- backtest \
    --run-dir runs/b9fd-26280550-26290549 \
    --end-block 26390549 \
    --max-transactions 30 \
    --route-limit 1 \
    --amount-mode "$mode" \
    --baseline-fee 300 \
    --target-fee 300
done
```

| Режим | Арбитражей | MEV начислено LP | Доп. газ отправителей | MEV − доп. газ | Прибавка к итоговой стоимости LP |
|---|---:|---:|---:|---:|---:|
| fixed | 29 | 54,67 USDC | 37,70 USDC | +16,97 USDC | +31,38 USDC |
| proportional | 18 | 179,90 USDC | 37,08 USDC | +142,82 USDC | +94,50 USDC |

То есть, исполнили меньше арбитражей (потому что некоторые маршруты просто были невыгодные, так как исходная транзакция, например, совсем невелика), а заработали больше! 

3. Сравниваем FIXED и PROPORTIONAL на следующих 30 свопах

В команде из шага 2 ставим `--end-block 26410000` (start_block написан в `/Users/admin/Desktop/mev/mev-finder-rs/runs/b9fd-26280550-26290549/plan.json` и равен analysis_block=26290549) и `--max-transactions 60`. 
То есть, всего у нас окно из 119 тыс блоков = 1.5 суток * 119_000 / 10_000 = 18 суток. 
Мы нашли 66 свопов с нашим прокси пулом в этом окне. 
В таблице учитываем только свопы 31–60 (блоки `26350636–26403857`).

| Режим | Арбитражей | MEV начислено LP | Доп. газ отправителей | MEV − доп. газ |
|---|---:|---:|---:|---:|
| fixed | 21 из 30 | 0,3652 USDC | 1,8819 USDC | −1,5167 USDC |
| proportional | 11 из 30 | 0,0016 USDC | 1,1928 USDC | −1,1912 USDC | 

| Режим | Арбитражей | MEV начислено LP | Комиссий начислено LP  | Доп. газ отправителей | MEV − доп. газ | IL | Прибавка к итоговой стоимости LP | final IL 
|---|---:|---:|---:|---:|

На новых свопах `proportional` потратил меньше газа и начислил меньше MEV. В обоих режимах ни на одном из 30 свопов MEV не покрыл дополнительный газ. 

[Результаты fixed](runs/b9fd-26280550-26290549/backtests/fixed-routes-1-through-26410000-run-01/protected.jsonl), [Результаты proportional](runs/b9fd-26280550-26290549/backtests/proportional-routes-1-through-26410000-run-01/protected.jsonl) 

Вывод: потери все равно снизили, но одна выгодная тразнакция может принести весь выигрыш в MEV. 

4. Тот же тест на новом прокси пуле: 

```bash  
cd /Users/admin/Desktop/mev/mev-finder-rs
run_dir=runs/5a5c-26356601-26359600

cargo run -- execute-plan \
--plan "$run_dir/plan.json" \                          
--output-dir "$run_dir" 
```

```bash 
for mode in fixed proportional; do
cargo run -- backtest \  
    --run-dir runs/5a5c-26356601-26359600-calibration17 \
    --end-block 26360633 \
    --max-transactions 100 \
    --route-limit 1 \
    --amount-mode "$mode" \
    --baseline-fee 300 \
    --target-fee 300 || break
done
``` 

| Режим | Арбитражей | MEV начислено LP | Доп. газ отправителей | MEV − доп. газ | Прибавка к Итоговой стоимости LP | 
|---|---:|---:|---:|---:|---:|
| fixed | 100 | 0,1359 USDC | 2,9788 USDC | −2,8429 USDC | +0,1328 USDC | 
| proportional | 99 | 0,0116 USDC | 2,9198 USDC | −2,9081 USDC | +0,0114 USDC |

На наших 100 свопах proportional дал медианный вход в 25 раз меньше фиксированного. Доход упал с 0,1359 до 0,0116 USDC, а дополнительный газ — всего с 2,98 до 2,92 USDС. 

То есть, оказалось, что стратегия proportional не самая эффективная. 

Вывод: проще делать fixed, плюс его можно откалибровать на бектесте и условно поставить fixed x 10.  

5. Тот же маршрут из пункта 4 (проверяем только его) и те же исторические свопы в бектесте, но теперь делаем MEV на разных размерах относительно исходно найденного (на котором данный маршрут лучше всего сработал). 

| Размер | Исполнено | MEV начислено LP, USDC | Доп. газ, USDC |
|---:|---:|---:|---:|
| 0,1× | 100/100 | 0,01457 | 2,8618 |
| 0,3× | 100/100 | 0,04291 | 2,8612 |
| 1× | 100/100 | 0,13589 | 2,8613 |
| 3× | 100/100 | 0,34582 | 2,8593 |
| **10×** | **100/100** | **0,45561** | **2,8619** |
| 30× | 0/100 | 0 | 4,8616 |
| 100× | 0/100 | 0 | 4,8616 |


То есть, совершая 10x объемы транзакций от исходной, смогли увеличить MEV в 3.35 раза при том же расходе газа. Но газ все еще не покрыли 

Вывод: нужно проверять более высокие размеры MEV. 

6. Пробуем трехпуловые маршурты в дополнение в двухпуловым 

Токен A = USDC. Токен B = WETH. 

Разрешенные промежуточные токены = [USDT]. 

Сначала ищем и оцениваем найденные маршруты. То есть, build-plan + execute-plan. Исполняем отдельно для двухпулового и трехпулового варианта. Хотя в целом, трехпуловый вариант уже включает в себя поиск и оценку двухпуловых маршрутов. 
```bash
for variant in two-pool with-usdt; do
run_dir="runs/5a5c-26359600-$variant"
extra=()

if [[ "$variant" == with-usdt ]]; then
    extra=(--intermediate-tokens 0xdAC17F958D2ee523a2206206994597C13D831ec7)
fi

if [[ ! -f "$run_dir/plan.json" ]]; then
    cargo run -- build-plan \
    --token-a 0xA0b86991c6218b36c1d19d4a2e9eb0ce3606eb48 \
    --token-b 0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2 \
    --proxy-pool-id 0x5a5c7cab5f55c7ea020e97d4fa6dd5d99270e56ce76afa61d8cbddec0af92060 \
    --max-reference-pools-per-pair 3 \
    --from-block 26356601 \
    --to-block 26359600 \
    --max-proxy-transactions 30 \
    --output "$run_dir/plan.json" \
    "${extra[@]}" || break
fi

cargo run -- execute-plan \
    --plan "$run_dir/plan.json" \
    --output-dir "$run_dir" || break
done
```

| Метрика | 2 пула | 3 пула через USDT |
|---|---:|---:|
| Маршрутов в плане | 12 | 36 |
| Свопов с положительным MEV | 12 из 30 | 2 из 30 |
| Сумма лучших положительных MEV по каждому свопу | 0,00030058 USDC | 0,00005701 USDC |
| Максимум MEV на одном свопе | 0,00008309 USDC | 0,00003000 USDC |

Вывод: добавление трехпулового цикла не дало рост в MEV при оценке маршрутов. 

---------- 

Улучшения 

Почему на бектесте берем цену USDC из НАШЕГО пула, хотя она постоянно меняется? 

Нужно ли пересмотреть логику отбора прокси пула? Сейчас берем максимальную ликвидность. 
- Да, пересмотрели, теперь берем максимальный объем торгов 

Добавляем возможость в команду `backtest` указать свой start_block 

Сохранять время калибровки и время бектеста (что мы запускаем через CLI команды) 

