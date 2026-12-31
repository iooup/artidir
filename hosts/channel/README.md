# hosts/channel

The `artidir-channel` crate: the core helper channel's service, apart from
any binding. It takes envelope lines for one host principal and the guests
that principal opens, runs them through the core's dispatcher on a small
pool of workers, and writes each reply and notification as a line.
Contract: [`spec/api.md` §1](../../spec/api.md#1-transport-neutral-envelope)
and [`spec/capabilities.md` §3 and §6](../../spec/capabilities.md#3-principals-and-minting).

- `artidir core --stdio` (`hosts/cli/src/core_stdio.rs`) binds it to the
  helper's standard input and output, for the shell.
- `artidir core --listen` (`hosts/cli/src/core_listen.rs`) binds one
  channel to each device's loopback connection, as `Host::device`
  ([decision 40](../../docs/decisions.md#40-devices)).
- The iOS app's in-process channel can bind it to a function call and a
  callback, so it carries no copy of this loop
  ([decision 22](../../docs/decisions.md#22-rust)).

Rules that are easy to break:

- `as` names the host by its channel name, or an instance that
  `guest.open` returned on this channel. A guest of another channel on the
  same core is refused: a list of the channel's own instances holds this,
  not the instance id, which is not a secret.
- Closing a channel ends what its principals hold and nothing else, so
  several channels can share one dispatcher.
- No lock is held while the binding's callback runs: the callback may close
  the channel.
- A device's own requests stop at the guests' deadline, as its guests' do;
  only the shell's run unbounded.
- A reply is always written; a notification only while the host still
  holds what it was given: `Host::holding` is asked before each one.
- A no from the host revokes the channel, and does not cut it: nothing
  waiting runs, nothing more is taken, no notification is written, and
  each request already running is still answered. That holds for
  `Host::admitting`'s no before a request runs, `Host::holding`'s before
  a notification, and the no of a step of a request already running,
  which stops that request where it is. A channel is cut only by its
  binding (`Channel::cut`), or, for a bounded host, by a line it cannot
  write.
- A step of a request already running asks `Host::stepping` where the
  host gives it, and `Host::holding` otherwise: the device listener
  answers a step from its last look at the record, and looks again at
  most once in 100 milliseconds for the connection. A notification always
  asks `Host::holding`, and each request `Host::admitting`, afresh.
