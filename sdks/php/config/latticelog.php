<?php

// LatticeLog for Laravel. Publish with: php artisan vendor:publish --tag=latticelog-config
return [

    // Local durable spool shared by every PHP process of the application (FPM workers, queue workers, artisan).
    // Keep it on persistent storage: records not yet shipped live only here.
    'spool' => env('LATTICELOG_SPOOL', storage_path('latticelog/spool')),

    // latticelog-server ingest endpoint and token. Without both, records stay in the spool and nothing is shipped.
    'endpoint' => env('LATTICELOG_ENDPOINT'),
    'token' => env('LATTICELOG_TOKEN'),
    'namespace' => env('LATTICELOG_NAMESPACE'),

    // Resource of every record: service.name and deployment.environment.name. Empty means config('app.name') and
    // config('app.env').
    'service' => env('LATTICELOG_SERVICE'),
    'environment' => env('LATTICELOG_ENVIRONMENT'),

    // Lowest level the latticelog channel writes (debug, info, notice, warning, error, critical, alert, emergency).
    'level' => env('LATTICELOG_LEVEL', env('LOG_LEVEL', 'debug')),

    // fast | balanced | durable (see the SDK README), and the spool size above which new records are refused.
    'durability' => env('LATTICELOG_DURABILITY', 'balanced'),
    'max_spool_bytes' => (int) env('LATTICELOG_MAX_SPOOL_BYTES', 512 * 1024 * 1024),

    // Seconds spent shipping at the end of each PHP process (after the response is sent under PHP-FPM), after each
    // queue job and between jobs of an idle worker, and after each Octane request. 0 turns that off: then ship with
    // `php artisan latticelog:ship` from the scheduler or cron.
    'ship_on_shutdown' => (float) env('LATTICELOG_SHIP_ON_SHUTDOWN', 2.0),
    'ship_in_workers' => (float) env('LATTICELOG_SHIP_IN_WORKERS', 2.0),

    // Header that carries the request id read by the LatticeLog\Laravel\RequestOperation middleware.
    'request_id_header' => env('LATTICELOG_REQUEST_ID_HEADER', 'X-Request-Id'),
];
