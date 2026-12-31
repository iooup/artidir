//! `watch.subscribe` and `watch.unsubscribe` (`spec/api.md` §3,
//! `spec/events.md`): subscriptions to exact files and single folders, whose
//! invalidations reach the caller through `Dispatcher::notifications`.

use super::{Result, fs_error, open_source};
use crate::policy::{self, Op, PrincipalKind};
use crate::refs::Ref;
use crate::rpc::api::{
    WatchSubscribeParams, WatchSubscribeResult, WatchUnsubscribeParams, WatchUnsubscribeResult,
};
use crate::rpc::dispatch::{Call, reply};
use crate::rpc::error::RpcError;
use crate::watch::{Target, WatchError};
use serde_json::value::RawValue;

/// `watch.subscribe`: `{ refs }` (files of one source) or `{ dir }`.
pub(super) fn watch_subscribe(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: WatchSubscribeParams = call.params()?;
    let (target, first) = match (params.refs, params.dir) {
        (Some(refs), None) => {
            let refs = refs
                .iter()
                .map(|r| call.parse_ref(r))
                .collect::<Result<Vec<Ref>>>()?;
            let first = refs
                .first()
                .cloned()
                .ok_or_else(|| RpcError::invalid_params("/refs", "at least one Ref"))?;
            if refs.iter().any(|r| r.source() != first.source()) {
                return Err(RpcError::invalid_params("/refs", "Refs of one source"));
            }
            // A page's database, which its program may keep open for days.
            let held = call.principal.kind == PrincipalKind::Guest
                && refs
                    .iter()
                    .any(|r| policy::check(call.capability, Op::Query, r).is_ok());
            let target = if held {
                Target::Held(refs)
            } else {
                Target::Files(refs)
            };
            (target, first)
        }
        (None, Some(dir)) => {
            let dir = call.parse_ref(&dir)?;
            (Target::Folder(dir.clone()), dir)
        }
        _ => return Err(RpcError::invalid_params("", "refs or dir")),
    };
    let (root, _) = open_source(call, &first)?;
    let allow = |r: &Ref| policy::check(call.capability, Op::Watch, r).is_ok();
    match call
        .dispatcher
        .watch
        .subscribe(call.ctx, call.principal, root, &target, &allow)
    {
        Ok((subscription, generation)) => reply(&WatchSubscribeResult {
            generation,
            subscription,
        }),
        Err(WatchError::Limit) => Err(RpcError::watch_limit()),
        Err(WatchError::Forbidden(named)) => {
            Err(RpcError::forbidden(Some(&named), Some(Op::Watch)))
        }
        Err(WatchError::Fs(error)) => Err(fs_error(call, error, Some(&first), Op::Watch)),
    }
}

/// `watch.unsubscribe`: ends the caller's subscription. An id it does not
/// hold changes nothing and is not an error, so no caller learns of
/// another's subscriptions.
pub(super) fn watch_unsubscribe(call: &Call<'_>) -> Result<Box<RawValue>> {
    let params: WatchUnsubscribeParams = call.params()?;
    call.dispatcher
        .watch
        .unsubscribe(call.principal, &params.subscription);
    reply(&WatchUnsubscribeResult {})
}
