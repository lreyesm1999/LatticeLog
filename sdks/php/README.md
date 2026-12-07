# LatticeLog SDK for PHP (P21, alpha)

Structured records in a **durable local spool shared** by every PHP process of the application, shipped to
`latticelog-server` with ingest protocol v1. PHP ≥ 8.1 with `json`, `zlib` and `mbstring`; `curl` is optional.

```php
require 'vendor/autoload.php';   // or: require 'sdks/php/src/autoload.php';

$log = new LatticeLog\Logger('/var/spool/shop', [
    'endpoint' => 'https://logs:7400', 'token' => getenv('LATTICELOG_TOKEN'),
    'service' => 'shop', 'namespace' => 'acme/prod',
]);
$log->operation('checkout', function () use ($log) {
    $log->error('payment failed for {order}', ['order' => 991, 'amount' => 19.99, 'exception' => $e ?? null]);
}, 'op-991');
```

- **Many processes**: every write takes a file lock, so all requests get unique, dense sequences. Tested with 6
  concurrent processes.
- **Shipping**: at the end of the request (`ship_on_shutdown`, 2 s by default, after `fastcgi_finish_request`) or
  from a worker or cron job: `LATTICELOG_TOKEN=... php bin/latticelog-ship.php /var/spool/shop https://logs:7400 acme/prod`.
  Only one process ships at a time.
- **Guarantees**: the same as the Python SDK. Server-side deduplication, nothing unconfirmed is deleted, and when the
  spool is full new records are rejected and counted.
- **Types**: `int` → Int64, `float` → Double (NaN and infinities included), `DateTimeInterface` → Timestamp,
  associative arrays → ordered map, lists → array. Strings that are not valid UTF-8 travel as bytes.

- **Levels**: `trace`, `debug`, `info`, `notice`, `warning`, `error`, `critical`, `alert`, `emergency`, `fatal`.
  Severities: debug 5, info and notice 9, warning 13, error 17, critical, alert, emergency and fatal 21.
- **Special keys**: `exception` (a `Throwable`: type, message, stack, previous exceptions), `event` (a string),
  `trace_id` (32 hex digits), `span_id` (16 hex digits) and `time` (a `DateTimeInterface`). A value of another type
  under one of those keys stays an ordinary attribute. `Logger` keeps the message as written; the PSR-3 and Monolog
  integrations below replace `{placeholders}`.

## Install

```sh
composer require "latticelog/latticelog:^0.1@alpha"   # alpha releases: the @alpha flag is needed
```

Without Composer, `require 'sdks/php/src/autoload.php'` loads `Logger`, `Sender` and `Spool` (the integrations below
need Composer for `psr/log`, Monolog and Laravel). To use a checkout instead of Packagist, add
`{"type": "path", "url": "/path/to/LatticeLog/sdks/php"}` to the `repositories` of your `composer.json`.

## PSR-3

`LatticeLog\PsrLogger` is a `Psr\Log\LoggerInterface` (psr/log 2 or 3) over a `Logger`, for libraries that take one:

```php
$psr = new LatticeLog\PsrLogger($log);
$psr->notice('order {order} shipped by {carrier}', ['order' => 991, 'carrier' => 'ups']);
```

`{placeholders}` are replaced with the context value of the same name when it is a scalar, `null`, a `Stringable` or a
date; every context value also stays a typed attribute. Unknown levels throw `Psr\Log\InvalidArgumentException`.
`Logger`'s own methods keep returning the record's local sequence, as before.

## Monolog 3

```php
$monolog = new Monolog\Logger('orders');
$monolog->pushProcessor(new Monolog\Processor\PsrLogMessageProcessor());   // optional: replace {placeholders}
$monolog->pushHandler(new LatticeLog\Monolog\LatticeLogHandler($log, Monolog\Level::Info));
```

The handler maps the level, the record time, the message, the context (`exception` included) and `extra` (an `extra`
key that is already in the context is kept as `extra.<key>`); the channel becomes the attribute `logger.name`. A record
that cannot be written to the spool is reported with `error_log()` and never throws into the application.

## Laravel 11, 12 and 13

The package registers itself (auto-discovery): a shared `Logger`, a `latticelog` log channel built with the Monolog
handler, the `latticelog:ship` command and shipping in queue and Octane workers. Set the server in `.env`:

```dotenv
LATTICELOG_ENDPOINT=https://logs.example.com:7400
LATTICELOG_TOKEN=...          # an ingest token from the server's tokens.json
LATTICELOG_NAMESPACE=acme/prod
```

Then either send everything to LatticeLog, or add it to the stack next to your current channels:

```dotenv
LOG_CHANNEL=latticelog
# or keep the file (or stderr, Slack...) and add LatticeLog:
LOG_CHANNEL=stack
LOG_STACK=single,latticelog
```

`Log::info(...)`, `report($e)`, `Log::withContext()` and `Log::shareContext()` reach LatticeLog with typed attributes;
`{placeholders}` are replaced as in Laravel's own channels. Every record carries `service.name` (`APP_NAME`) and
`deployment.environment.name` (`APP_ENV`). To change the defaults (spool folder, level, durability, shipping budgets),
publish the configuration: `php artisan vendor:publish --tag=latticelog-config`. A `latticelog` channel of your own in
`config/logging.php` replaces the built-in one.

**Shipping.** Records go first to the spool (`storage/latticelog/spool` by default), then to the server:

- PHP-FPM requests and artisan commands ship when the process ends, after the response is sent
  (`LATTICELOG_SHIP_ON_SHUTDOWN`, 2 s).
- Queue workers ship before taking each job (so after the previous job and its error report) and while idle; Octane
  workers after each request (`LATTICELOG_SHIP_IN_WORKERS`, 2 s).
- What is not shipped then stays in the spool for the next attempt. To ship on a schedule as well, add
  `Schedule::command('latticelog:ship')->everyMinute();` to `routes/console.php`.

In a container, put the spool on a volume (`LATTICELOG_SPOOL`): records not yet shipped are lost with the container's
own filesystem.

**One operation per request (optional).** The `LatticeLog\Laravel\RequestOperation` middleware gives every record
written while a request is handled the same `operation_id`: the `X-Request-Id` header when present and valid (1 to 128
letters, digits and `. _ : -`), otherwise a random id. In `bootstrap/app.php`:

```php
->withMiddleware(function (Middleware $middleware) {
    $middleware->append(\LatticeLog\Laravel\RequestOperation::class);
})
```

## Tests

- `composer install && vendor/bin/phpunit`: the `Logger`, the PSR-3 adapter, the Monolog handler (`--testsuite sdk`)
  and the Laravel integration on Orchestra Testbench (`--testsuite laravel`). CI runs them on PHP 8.1 to 8.5 and
  Laravel 11, 12 and 13.
- Against the real server: [`tests/sdk/interop.py`](../../tests/sdk/interop.py), checks `php` and `php-burst`
  (`tests/sdk/php_smoke.php`).

## Releases

Packagist reads [`lreyesm1999/latticelog-php`](https://github.com/lreyesm1999/latticelog-php), a read-only mirror of
this folder kept by [`.github/workflows/php-package.yml`](../../.github/workflows/php-package.yml). A tag
`php-vX.Y.Z` (or `php-vX.Y.Z-alpha.N`) on main becomes the release `vX.Y.Z` of `latticelog/latticelog`. Issues and
pull requests go to this repository.
