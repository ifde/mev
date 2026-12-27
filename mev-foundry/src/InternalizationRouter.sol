// SPDX-License-Identifier: MIT
pragma solidity 0.8.26;

import {IPoolManager} from "@uniswap/v4-core/src/interfaces/IPoolManager.sol";
import {PoolKey} from "@uniswap/v4-core/src/types/PoolKey.sol";
import {PoolId} from "@uniswap/v4-core/src/types/PoolId.sol";
import {Currency} from "@uniswap/v4-core/src/types/Currency.sol";
import {BalanceDelta} from "@uniswap/v4-core/src/types/BalanceDelta.sol";
import {SwapParams} from "@uniswap/v4-core/src/types/PoolOperation.sol";
import {TickMath} from "@uniswap/v4-core/src/libraries/TickMath.sol";
import {FullMath} from "@uniswap/v4-core/src/libraries/FullMath.sol";
import {StateLibrary} from "@uniswap/v4-core/src/libraries/StateLibrary.sol";

struct BackrunRoute {
    uint256 id;
    Currency input;
    uint128 amount;
    uint32 gridPpm;
    PoolKey[] hops;
}

contract InternalizationRouter {
    uint256 private constant PPM = 1_000_000;
    IPoolManager public immutable manager;
    PoolId public immutable targetId; // автоматически создается геттер .targetId(). Сеттер не создается
    address public immutable hook;
    uint256 public immutable routeLimit;
    uint256 public immutable attemptGas;
    bool public immutable proportional;
    BackrunRoute[] private routes;
    bool private active;

    event Attempt(
        uint256 indexed id,
        uint256 amountIn,
        int256 profit,
        uint256 gasUsed,
        bool quoted,
        bytes reason
    );
    event Executed(
        uint256 indexed id,
        address token,
        uint256 amountIn,
        uint256 amountOut,
        uint256 profit
    );
    event ExecutionFailed(uint256 indexed id, bytes reason);
    event SearchPrice(uint160 sqrtPriceX96);
    error Quote(int256 profit);
    error ProbeFailed(bytes reason);
    error IncompleteSwap();

    constructor(
        IPoolManager pm,
        PoolKey memory target,
        BackrunRoute[] memory choices,
        uint256 n,
        uint256 gasCap,
        bool scaleAmount
    ) {
        require(
            n > 0 && n <= choices.length && choices.length <= 5 && gasCap > 0
        );
        manager = pm;
        hook = address(target.hooks);
        targetId = target.toId();
        routeLimit = n;
        attemptGas = gasCap;
        proportional = scaleAmount;
        for (uint256 i; i < n; ++i) {
            BackrunRoute memory r = choices[i];
            require(r.hops.length >= 2);
            require(
                scaleAmount ? r.gridPpm > 0 && r.gridPpm <= PPM : r.amount > 0
            );
            require(r.input == target.currency0 || r.input == target.currency1);
            BackrunRoute storage saved = routes.push();
            saved.id = r.id;
            saved.input = r.input;
            saved.amount = r.amount;
            saved.gridPpm = r.gridPpm;
            Currency current = r.input;
            uint256 targetVisits;
            for (uint256 j; j < r.hops.length; ++j) {
                PoolKey memory pool = r.hops[j];
                if (PoolId.unwrap(pool.toId()) == PoolId.unwrap(target.toId()))
                    ++targetVisits;
                require(current == pool.currency0 || current == pool.currency1);
                current = current == pool.currency0
                    ? pool.currency1
                    : pool.currency0;
                saved.hops.push(pool);
            }
            require(current == r.input && targetVisits == 1);
        }
    }

    // Called inside the user's existing PoolManager.unlock.
    function search(PoolKey calldata target, BalanceDelta userDelta) external {
        require(
            msg.sender == hook &&
                PoolId.unwrap(target.toId()) == PoolId.unwrap(targetId)
        );
        if (active) return;
        active = true;
        (uint160 price, , , ) = StateLibrary.getSlot0(manager, targetId);
        emit SearchPrice(price);
        uint256 best;
        uint256 bestProfit;
        uint128 bestAmount;
        for (uint256 i; i < routeLimit; ++i) {
            uint128 amountIn = _routeAmount(
                routes[i],
                target.currency0,
                userDelta
            );
            if (amountIn == 0) continue;
            int256 profit = _probe(i, amountIn);
            if (
                profit > 0 &&
                (bestProfit == 0 ||
                    _better(
                        i,
                        uint256(profit),
                        best,
                        bestProfit,
                        target.currency0,
                        price
                    ))
            ) {
                best = i;
                bestProfit = uint256(profit);
                bestAmount = amountIn;
            }
        }
        if (bestProfit > 0) {
            try
                this.execute{gas: attemptGas}(best, target, bestAmount)
            {} catch (bytes memory reason) {
                emit ExecutionFailed(routes[best].id, reason);
            }
        }
        active = false;
    }

    function _probe(
        uint256 index,
        uint128 amountIn
    ) private returns (int256 profit) {
        uint256 beforeGas = gasleft();
        try this.preview{gas: attemptGas}(index, amountIn) {
            revert();
        } catch (bytes memory reason) {
            bool quoted = reason.length == 36 &&
                bytes4(reason) == Quote.selector;
            if (quoted) {
                assembly ("memory-safe") {
                    profit := mload(add(reason, 36))
                }
            }
            emit Attempt(
                routes[index].id,
                amountIn,
                profit,
                beforeGas - gasleft(),
                quoted,
                quoted ? bytes("") : reason
            );
        }
    }

    function _routeAmount(
        BackrunRoute storage route,
        Currency currency0,
        BalanceDelta userDelta
    ) private view returns (uint128) {
        if (!proportional) return route.amount;
        int256 delta = route.input == currency0
            ? userDelta.amount0()
            : userDelta.amount1();
        uint256 magnitude = uint256(delta < 0 ? -delta : delta);
        return uint128((magnitude * route.gridPpm) / PPM);
    }

    // Compare raw amounts at currency1/currency0 = (sqrtPriceX96 / 2^96)^2.
    // Integer comparison in currency1 avoids rounding sub-micro-USDC WETH profits to zero.
    function _better(
        uint256 i,
        uint256 p,
        uint256 j,
        uint256 q,
        Currency c0,
        uint160 price
    ) private view returns (bool) {
        if (routes[i].input == routes[j].input) return p > q;
        bool firstIs0 = routes[i].input == c0;
        uint256 raw0 = firstIs0 ? p : q;
        uint256 raw1 = firstIs0 ? q : p;
        uint256 ratio = price <= type(uint128).max
            ? uint256(price) * price
            : FullMath.mulDiv(price, price, 1 << 64);
        uint256 scale = price <= type(uint128).max ? 1 << 192 : 1 << 128;
        // Compare via quotient and remainder so ties retain registry priority.
        uint256 converted = FullMath.mulDiv(raw0, ratio, scale);
        return
            firstIs0
                ? converted > raw1 ||
                    (converted == raw1 && mulmod(raw0, ratio, scale) != 0)
                : raw1 > converted;
    }

    function preview(uint256 index, uint128 amountIn) external {
        require(msg.sender == address(this));
        // Wrapping a failed external hop prevents it from impersonating a successful Quote.
        try this.swapCycle(index, amountIn) returns (int256 profit) {
            revert Quote(profit);
        } catch (bytes memory reason) {
            revert ProbeFailed(reason);
        }
    }

    function execute(
        uint256 index,
        PoolKey calldata target,
        uint128 amountIn
    ) external {
        require(msg.sender == address(this));
        int256 result = this.swapCycle(index, amountIn);
        require(result > 0);
        BackrunRoute storage r = routes[index];
        uint256 profit = uint256(result);
        bool token0 = r.input == target.currency0;
        manager.donate(target, token0 ? profit : 0, token0 ? 0 : profit, "");
        emit Executed(
            r.id,
            Currency.unwrap(r.input),
            amountIn,
            uint256(amountIn) + profit,
            profit
        );
    }

    function swapCycle(
        uint256 index,
        uint128 amountIn
    ) external returns (int256) {
        require(msg.sender == address(this));
        BackrunRoute storage r = routes[index];
        Currency input = r.input;
        int256 amount = int256(uint256(amountIn));
        for (uint256 i; i < r.hops.length; ++i) {
            PoolKey memory key = r.hops[i];
            bool zeroForOne = input == key.currency0;
            BalanceDelta delta = manager.swap(
                key,
                SwapParams(
                    zeroForOne,
                    -amount,
                    zeroForOne
                        ? TickMath.MIN_SQRT_PRICE + 1
                        : TickMath.MAX_SQRT_PRICE - 1
                ),
                ""
            );
            if (
                int256(zeroForOne ? delta.amount0() : delta.amount1()) !=
                -amount
            ) revert IncompleteSwap();
            amount = zeroForOne ? delta.amount1() : delta.amount0();
            if (amount <= 0) revert IncompleteSwap();
            input = zeroForOne ? key.currency1 : key.currency0;
        }
        return amount - int256(uint256(amountIn));
    }
}
