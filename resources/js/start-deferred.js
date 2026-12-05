(function () {
    // Deferred scripts have all run by DOMContentLoaded, so run() starts at
    // the same moment as without defer_assets. Anything still queued is
    // replayed first, and the banner stays hidden until the stylesheet lands.
    var start = function () {
        var deferred = window._ccDeferred;
        if (!deferred.flush()) {
            if (window.console && console.warn) {
                console.warn('cookieconsent: cookieconsent.umd.js did not load');
            }
            return;
        }
        deferred.hideUntilStyled();
        window.CookieConsent.run(config);
    };
    if (document.readyState === 'loading') {
        document.addEventListener('DOMContentLoaded', start);
    } else {
        start();
    }
})();
