# nexa-router

Answers one question, as a value: **for this package, on this machine, for this operation — which
variant, which backend, which identifier, and why?**

## What it is

A thin, honest wrapper around the selector in `nexa_backend::select`. It converts the platform
report and the manifest's variants into the shapes the selector reasons about
(`nexa_router::target`, `nexa_router::variants`), calls the selector once, and returns a [`Route`]
that carries:

- the chosen variant, backend and identifier (in the backend's own vocabulary);
- the capabilities the operation requires and the ones the backend actually has here;
- whether the change needs root;
- **every** other variant and the check that rejected it (`RejectionRow { variant, check, reason }`);
- warnings that did not change the answer (a broken sibling variant, an unusual source).

It does not reimplement selection, and it does not execute anything: `nexa-exec` turns a `Route`
into a plan, and the CLI prints it before asking any backend to do anything.

## The three entry points

| Call | Answers |
| --- | --- |
| `Router::route(&request)` | the route, or a `RouteError` explaining that nothing fits |
| `Router::decide(&request)` | the route **plus** the alternatives, so a caller can offer a choice |
| `Router::route_pinned(&request, backend, variant)` | the route, failing if the pin is not available |
| `Router::alternatives(&request)` | what else this machine could do, ranked |

`Strictness` is how the flags bind: `Free` (neither `--backend` nor `--variant`), `Restricted`
(anything else is a structural error, never a quiet substitution), and `Only` (a choice the fallback
procedure has already confirmed with the user).

## Nothing falls back

A `RouteError` is final. There is no path from "no usable variant" to "build it with Nix instead";
the caller receives the rejections and either shows them or acts on them. Whether a route is
performed by `nexa-transaction` (Nix store paths) or `nexa-exec` (a manager's package name) is
decided by the route's `Source`, and the part that cannot perform it says so by name.

## Output

`Route` and `Decision` are `Serialize`, so `nexa install --json` prints the same decision the
human-readable form explains, including the rejections. `Route::explain()` is the text form.
