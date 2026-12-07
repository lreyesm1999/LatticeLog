<?php
declare(strict_types=1);

namespace LatticeLog\Laravel;

use Illuminate\Console\Command;
use LatticeLog\Logger;

/**
 * Ships the spool to latticelog-server, for the scheduler or cron:
 *
 *   Schedule::command('latticelog:ship')->everyMinute();   // routes/console.php
 *
 * Only one process ships at a time; another one shipping is not an error.
 */
final class ShipCommand extends Command
{
    protected $signature = 'latticelog:ship {--seconds=50 : Time budget in seconds}';

    protected $description = 'Ship the LatticeLog spool to latticelog-server';

    public function handle(Logger $logger): int
    {
        $sender = $logger->sender();
        if ($sender === null) {
            $this->error('LatticeLog: set LATTICELOG_ENDPOINT and LATTICELOG_TOKEN to ship.');
            return self::FAILURE;
        }
        try {
            $committed = $sender->ship(max(0.1, (float)$this->option('seconds')));
        } catch (\Throwable $e) {
            $this->error($e->getMessage());
            return self::FAILURE;
        }
        if ($committed === null) {
            $this->line('Another process is shipping.');
            return self::SUCCESS;
        }
        $pending = $logger->spool()->readAfter($committed, 1) !== [];
        $this->line("Committed through $committed" . ($pending ? ', records still pending' : ', spool shipped') . '.');
        if ($sender->lastError !== null) {
            $this->warn("Last error: {$sender->lastError}");
            return self::FAILURE;
        }
        return self::SUCCESS;
    }
}
