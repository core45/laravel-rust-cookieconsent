(function () {
    var start = function () { window.CookieConsent.run(config); };
    if (document.readyState === 'loading') {
        document.addEventListener('DOMContentLoaded', start);
    } else {
        start();
    }
})();
