<?php
declare(strict_types=1);

namespace LatticeLog\Monolog;

use LatticeLog\Logger;
use Monolog\Handler\AbstractProcessingHandler;
use Monolog\Level;
use Monolog\LogRecord;

/**
 * Monolog 3 handler that writes each record to a LatticeLog spool:
 *
 *   $monolog->pushHandler(new \LatticeLog\Monolog\LatticeLogHandler($log));
 *
 * Mapping: the level becomes the severity (debug 5, info and notice 9, warning 13, error 17, critical, alert and
 * emergency 21), the record time the event time, the message the body (as Monolog hands it over: placeholders are
 * replaced only if a PsrLogMessageProcessor ran). Every context value becomes a typed attribute; 'exception' (a
 * Throwable) becomes the record's exception, with its type, message, stack and previous exceptions. 'extra' values
 * from processors become attributes too; one whose name is already in the context is kept as "extra.<name>". The
 * channel is the attribute "logger.name" unless the context sets it.
 *
 * Writing to the spool never throws into the application: a record that cannot be written is reported through
 * error_log() and dropped. Shipping is the Logger's (at the end of the process, or latticelog:ship / latticelog-ship.php).
 */
final class LatticeLogHandler extends AbstractProcessingHandler
{
    private bool $reported = false;

    public function __construct(private readonly Logger $logger, int|string|Level $level = Level::Debug, bool $bubble = true)
    {
        parent::__construct($level, $bubble);
    }

    public function logger(): Logger
    {
        return $this->logger;
    }

    protected function write(LogRecord $record): void
    {
        $attributes = $record->context;
        foreach ($record->extra as $name => $value) {
            $attributes[array_key_exists($name, $attributes) ? "extra.$name" : $name] = $value;
        }
        $attributes += ['logger.name' => $record->channel];
        try {
            $this->logger->log($record->level->toPsrLogLevel(), $record->message, $attributes, $record->datetime);
        } catch (\Throwable $e) {
            if (!$this->reported) {
                $this->reported = true; // once per handler, so a broken spool does not flood the error log
                error_log('LatticeLog: a log record could not be written to the spool and was dropped: ' . $e->getMessage());
            }
        }
    }
}
