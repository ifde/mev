// ==============================
// По параметрам пула создаёт PoolKey, хеширует и получает PoolId.
// Повторяет логику Solidity: keccak256(abi.encode(PoolKey)).
// ==============================

use alloy::{
    primitives::{
        Address, B256,
        aliases::{I24, U24},
        keccak256,
    },
    sol_types::SolValue,
};
use anyhow::{Context, Result};

use crate::v4::PoolKey;

// по ключу пула получит его id (по сути, просто зашифрованное значение через keccak256) 
pub fn pool_id_from_key(
    currency0: Address,
    currency1: Address,
    fee: u32,
    tick_spacing: i32,
    hooks: Address,
) -> Result<B256> { // id это 256 байт 
    let tick_spacing =
        I24::try_from(tick_spacing).context("tick_spacing does not fit Solidity int24")?;

    let key = PoolKey {
        currency0,
        currency1,
        fee: U24::from(fee),
        tickSpacing: tick_spacing,
        hooks,
    };

    Ok(keccak256(key.abi_encode()))
}
