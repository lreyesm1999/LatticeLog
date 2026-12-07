<?php
declare(strict_types=1);

namespace LatticeLog\Laravel;

use Illuminate\Contracts\Events\Dispatcher;
use Illuminate\Queue\Events\Looping;
use Illuminate\Queue\Events\WorkerStopping;
use Illuminate\Support\ServiceProvider;
use LatticeLog\Logger;
use LatticeLog\Monolog\LatticeLogHandler;
use LatticeLog\PsrLogger;
use Monolog\Processor\PsrLogMessageProcessor;

/**
 * Laravel integration (auto-discovered): config/latticelog.php, one shared Logger, the "latticelog" log channel,
 * the latticelog:ship command, and shipping in long-running processes (queue workers, Octane).
 *
 * PHP-FPM requests and artisan commands ship when the process ends (the Logger's shutdown function, after the
 * response is sent). Queue workers and Octane workers do not end between jobs or requests, so they ship from the
 * Looping/WorkerStopping queue events and Octane's RequestTerminated event.
 */
final class LatticeLogServiceProvider extends ServiceProvider
{
    public function register(): void
    {
        $this->mergeConfigFrom(__DIR__ . '/../../../config/latticelog.php', 'latticelog');

        $this->app->singleton(Logger::class, static function ($app): Logger {
            $c = $app['config']['latticelog'];
            $options = [
                'min_level' => 'trace', // the channel's level filters; the Logger keeps what it is given
                'durability' => $c['durability'] ?? 'balanced',
                'max_spool_bytes' => (int)($c['max_spool_bytes'] ?? 512 * 1024 * 1024),
                'ship_on_shutdown' => (float)($c['ship_on_shutdown'] ?? 2.0),
                'resource' => array_filter([
                    'service.name' => ($c['service'] ?? null) ?: $app['config']['app.name'],
                    'deployment.environment.name' => ($c['environment'] ?? null) ?: $app['config']['app.env'],
                ], static fn ($v) => $v !== null && $v !== ''),
            ];
            if (!empty($c['endpoint']) && !empty($c['token'])) {
                $options += ['endpoint' => (string)$c['endpoint'], 'token' => (string)$c['token']];
                if (!empty($c['namespace'])) {
                    $options['namespace'] = (string)$c['namespace'];
                }
            }
            return new Logger((string)$c['spool'], $options);
        });
        $this->app->singleton(PsrLogger::class, static fn ($app) => new PsrLogger($app->make(Logger::class)));

        // The channel, unless the application defines its own "latticelog" channel in config/logging.php.
        $config = $this->app['config'];
        if (!$config->has('logging.channels.latticelog')) {
            $config->set('logging.channels.latticelog', [
                'driver' => 'monolog',
                'handler' => LatticeLogHandler::class,
                'level' => $config->get('latticelog.level', 'debug'),
                // {placeholders} replaced as in Laravel's own channels; the values also stay typed attributes.
                'processors' => [PsrLogMessageProcessor::class],
            ]);
        }
    }

    public function boot(): void
    {
        if ($this->app->runningInConsole()) {
            $this->publishes([__DIR__ . '/../../../config/latticelog.php' => $this->app->configPath('latticelog.php')], 'latticelog-config');
            $this->commands([ShipCommand::class]);
        }

        $budget = (float)$this->app['config']->get('latticelog.ship_in_workers', 2.0);
        if ($budget <= 0) {
            return;
        }
        $ship = function () use ($budget): void {
            // Only if something already resolved the Logger: an idle worker that never logged has nothing to ship.
            if ($this->app->resolved(Logger::class)) {
                self::ship($this->app->make(Logger::class), $budget);
            }
        };
        $events = $this->app->make(Dispatcher::class);
        // Looping fires before each job a worker takes, so after the previous job and its error report; also while idle.
        $events->listen(Looping::class, $ship);
        $events->listen(WorkerStopping::class, $ship);
        $events->listen('Laravel\Octane\Events\RequestTerminated', $ship);
        $events->listen('Laravel\Octane\Events\TaskTerminated', $ship);
        $events->listen('Laravel\Octane\Events\TickTerminated', $ship);
    }

    /** Ships with a time budget; never throws (what is not shipped stays in the spool for the next attempt). */
    public static function ship(Logger $logger, float $budgetSeconds): ?int
    {
        try {
            return $logger->sender()?->ship($budgetSeconds);
        } catch (\Throwable $e) {
            error_log('LatticeLog: shipping failed, records stay in the spool: ' . $e->getMessage());
            return null;
        }
    }
}
