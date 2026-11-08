// Also compiled and dispatched by the HTTP allocation-profile unit test.
function logArguments() {
    console.log();
    console.log('logger', 7, null, true, 'é');
}
logArguments();
if (typeof serve === 'function') {
    serve(function () {
        logArguments();
        return new Response('ok');
    });
}
