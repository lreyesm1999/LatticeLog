<?php
declare(strict_types=1);

namespace LatticeLog\Laravel;

use Closure;
use Illuminate\Http\Request;
use LatticeLog\Logger;

/**
 * Optional middleware: runs each HTTP request inside a LatticeLog operation, so every record written while it is
 * handled (exception reports included) carries the same operation_id. The id is the request's X-Request-Id header
 * (config latticelog.request_id_header) when it is 1 to 128 characters of letters, digits and . _ : -, otherwise a
 * new random id. Register it in bootstrap/app.php:
 *
 *   ->withMiddleware(fn (Middleware $m) => $m->append(\LatticeLog\Laravel\RequestOperation::class))
 */
final class RequestOperation
{
    public function __construct(private readonly Logger $logger)
    {
    }

    public function handle(Request $request, Closure $next): mixed
    {
        $header = (string)config('latticelog.request_id_header', 'X-Request-Id');
        $incoming = $request->headers->get($header);
        $id = is_string($incoming) && preg_match('/\A[A-Za-z0-9._:-]{1,128}\z/', $incoming) === 1 ? $incoming : null;
        $attributes = ['http.request.method' => $request->getMethod(), 'url.path' => '/' . ltrim($request->path(), '/')];
        return $this->logger->operation('http.request', static fn () => $next($request), $id, $attributes);
    }
}
