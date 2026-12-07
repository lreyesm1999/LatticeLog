<?php
declare(strict_types=1);

namespace LatticeLog\Tests;

use LatticeLog\Spool;

/** A fresh spool directory per test, and the records written to it. */
trait SpoolFixture
{
    private string $spoolDir;

    protected function newSpoolDir(): string
    {
        $this->spoolDir = sys_get_temp_dir() . DIRECTORY_SEPARATOR . 'latticelog-php-test-' . bin2hex(random_bytes(6));
        return $this->spoolDir;
    }

    /** @return list<array<string,mixed>> */
    protected function spooled(): array
    {
        return (new Spool($this->spoolDir))->readAfter(0, 100_000);
    }

    /** @return array<string,mixed> attributes of a record as name => encoded value */
    protected static function attributes(array $record): array
    {
        $out = [];
        foreach ($record['attributes'] ?? [] as [$name, $value]) {
            $out[$name] = $value;
        }
        return $out;
    }

    protected function removeSpoolDir(): void
    {
        if (!isset($this->spoolDir) || !is_dir($this->spoolDir)) {
            return;
        }
        $it = new \RecursiveIteratorIterator(new \RecursiveDirectoryIterator($this->spoolDir, \FilesystemIterator::SKIP_DOTS), \RecursiveIteratorIterator::CHILD_FIRST);
        foreach ($it as $f) {
            $f->isDir() ? @rmdir($f->getPathname()) : @unlink($f->getPathname());
        }
        @rmdir($this->spoolDir);
    }
}
