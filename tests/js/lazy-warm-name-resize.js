var nativeNameResizeResult = 17;
function nativeNameResizeBody() {
    return [nativeNameResizeResult, 'resize-deferred-result'].join('|');
}

// The native unit test calls this body after arranging a real index boundary.
// The ordinary JS runner still executes and checks the body itself.
if (typeof nativeNameResizeExternalDriver === 'undefined') {
    if (nativeNameResizeBody() !== '17|resize-deferred-result') {
        throw new Error('name resize fixture result');
    }
}
