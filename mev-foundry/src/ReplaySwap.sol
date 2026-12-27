// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.24;

import {PoolSwapTest} from "@uniswap/v4-core/src/test/PoolSwapTest.sol";
import {IPoolManager} from "@uniswap/v4-core/src/interfaces/IPoolManager.sol";

// Uniswap v4 все пулы находятся внутри одного главного смарт-контракта  PoolManager
// В него нельзя просто отправить токены и получить другие
// Вместо этого посредник смарт-конкракт (роутер, PoolSwapTest) вызывает manager.unlock(...)
// PoolManager в ответ дергает функцию unlockCallback у роутера,
// внутри которой происходит сам обмен (manager.swap) и взаиморасчеты (settlement)

// PoolSwapTest это упрощенная версия mainnet роутера

// Локальный replay использует готовый swap/settlement из Uniswap.
contract ReplaySwap is PoolSwapTest {
    constructor(IPoolManager manager) PoolSwapTest(manager) {}
}
