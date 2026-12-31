/* The Blank Page — spec v1 §8.1 / §8.2 upcoming hero and "Start at time" client behavior.
 *
 * Plain ES2020 JavaScript served directly from /static/start-at-time.js (no Node build step).
 * Guarantees:
 * - Server-side session start and event recording NEVER depend on popups or this script.
 * - Enabling "Start at time" immediately runs a popup capability test (opens about:blank,
 *   confirms it opened, closes it immediately, never keeps an empty window reservation,
 *   and warns with instructions if not confirmed within 1 second).
 * - At the planned time, if the author is connected with a hero loaded and Start at time
 *   enabled, we attempt window.open() of the live session and report to the server (which
 *   deduplicates and notifies the author by email and author-only push where configured)
 *   if the browser blocks the window.
 */
(function () {
  'use strict';

  var POPUP_TEST_TIMEOUT_MS = 1000;
  var attemptedAutoOpen = {};
  var reportedPopupFailure = {};
  var currentSkewMs = 0;
  var tickTimer = null;
  var autoCheckTimer = null;

  function popupInstructions() {
    return (
      'Popups appear to be blocked by your browser. To allow the live window at the scheduled time: ' +
      'click the popup-blocked icon in the address bar (or open browser Settings → Privacy & security → Site settings → Pop-ups and redirects) ' +
      'and allow pop-ups for this site, then toggle Start at time off and on again to re-test. ' +
      'Note: even after a successful test, a browser may block a later automatic window; the server still starts and records the session regardless.'
    );
  }

  function findFeedbackEl(el) {
    var root = el.closest('[data-upcoming-hero]') || document;
    return (
      root.querySelector('[data-hero-feedback]') ||
      root.querySelector('[data-start-at-time-feedback]') ||
      null
    );
  }

  function findWarningEl(el) {
    var root = el.closest('[data-upcoming-hero]') || document;
    return root.querySelector('[data-hero-popup-warning]') || null;
  }

  function showPopupResult(checkbox, ok) {
    var feedback = findFeedbackEl(checkbox);
    var warning = findWarningEl(checkbox);
    if (ok) {
      if (warning) {
        warning.textContent = '';
        warning.hidden = true;
      }
      if (feedback) {
        feedback.textContent =
          'Popup test succeeded (temporary window closed immediately). Browser rules can still block the later scheduled window; server auto-start is independent of popups.';
      }
    } else {
      var msg = popupInstructions();
      if (warning) {
        warning.textContent = msg;
        warning.hidden = false;
      } else if (feedback) {
        feedback.textContent = msg;
      }
    }
  }

  // Runs synchronously inside the user gesture; never holds an empty window open.
  function runPopupCapabilityTest(checkbox) {
    var confirmed = false;
    var win = null;
    try {
      win = window.open('about:blank', '_blank');
      if (win && !win.closed) {
        confirmed = true;
      }
    } catch (_e) {
      confirmed = false;
    }

    var settled = false;
    function finish(ok) {
      if (settled) return;
      settled = true;
      // Always close immediately — never keep an empty reservation window.
      try {
        if (win && !win.closed) win.close();
      } catch (_e) {}
      var actuallyClosed = true;
      try {
        actuallyClosed = !win || win.closed;
      } catch (_e2) {}
      var success = ok && confirmed && actuallyClosed;
      showPopupResult(checkbox, success);
    }

    if (confirmed) {
      finish(true);
      return;
    }

    // If no confirmation is received within one second, warn with instructions.
    setTimeout(function () {
      finish(false);
    }, POPUP_TEST_TIMEOUT_MS);
  }

  // Global popup test hook on any "Start at time" checkbox marked data-start-at-time-checkbox.
  document.addEventListener('change', function (ev) {
    var el = ev.target;
    if (!el || !el.matches || !el.matches('input[data-start-at-time-checkbox]')) return;
    if (el.checked) {
      runPopupCapabilityTest(el);
      // Hero switch auto-submits its toggle form after running the test.
      if (el.hasAttribute('data-hero-start-at-time-switch')) {
        var form = el.form;
        if (form) {
          if (typeof form.requestSubmit === 'function') form.requestSubmit();
          else form.submit();
        }
      }
    }
  });

  function pad2(n) {
    return String(n).padStart(2, '0');
  }

  function formatDuration(ms) {
    var totalSec = Math.max(0, Math.floor(ms / 1000));
    var days = Math.floor(totalSec / 86400);
    var hours = Math.floor((totalSec % 86400) / 3600);
    var mins = Math.floor((totalSec % 3600) / 60);
    var secs = totalSec % 60;
    var parts = [];
    if (days > 0) parts.push(days + 'd');
    if (days > 0 || hours > 0) parts.push(hours + 'h');
    parts.push(pad2(mins) + 'm');
    parts.push(pad2(secs) + 's');
    return parts.join(' ');
  }

  function reportAutoOpenFailed(id, csrfToken) {
    if (reportedPopupFailure[id]) return;
    reportedPopupFailure[id] = true;
    var body = new URLSearchParams();
    body.set('csrf_token', csrfToken);
    fetch('/author/performances/' + encodeURIComponent(id) + '/auto-open-failed', {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'content-type': 'application/x-www-form-urlencoded' },
      body: body.toString(),
    }).catch(function () {});
  }

  function tryAutoOpenNow(aside) {
    var id = aside.getAttribute('data-performance-id') || '';
    var plannedMs = parseInt(aside.getAttribute('data-planned-ms') || '0', 10);
    var startAtTime = aside.getAttribute('data-start-at-time') === 'true';
    var csrf = aside.getAttribute('data-csrf-token') || '';
    if (!id || !startAtTime || !plannedMs) return;
    if (Date.now() + currentSkewMs < plannedMs) return;
    if (attemptedAutoOpen[id]) return;
    attemptedAutoOpen[id] = true;

    var feedback = aside.querySelector('[data-hero-feedback]');
    var win = null;
    try {
      win = window.open('/author/performances/' + encodeURIComponent(id), '_blank');
    } catch (_e) {
      win = null;
    }
    var blockedNow = !win || win.closed;
    function confirmAndReport() {
      var stillClosed = !win;
      try {
        if (win && win.closed) stillClosed = true;
      } catch (_e) {}
      if (blockedNow || stillClosed) {
        if (feedback) {
          feedback.textContent =
            'Automatic window opening was blocked by the browser. The session is still started by the server — click "Open live session" to enter. You are being notified by author email/push where configured.';
        }
        reportAutoOpenFailed(id, csrf);
      } else if (feedback) {
        feedback.textContent = 'Live session window opened; server start proceeds automatically.';
      }
    }
    confirmAndReport();
    // Re-verify once after 1s in case a popup was opened and immediately closed.
    setTimeout(confirmAndReport, 1000);
  }

  function bindHero(aside) {
    var plannedMs = parseInt(aside.getAttribute('data-planned-ms') || '0', 10);
    var serverNowMs = parseInt(aside.getAttribute('data-server-now-ms') || '0', 10);
    if (serverNowMs) currentSkewMs = serverNowMs - Date.now();

    var countdownEl = aside.querySelector('[data-hero-countdown]');
    var startBtn = aside.querySelector('[data-hero-start-btn]');
    var dueNote = aside.querySelector('[data-hero-due-note]');

    function updateCountdown() {
      var nowMs = Date.now() + currentSkewMs;
      var diff = plannedMs - nowMs;
      if (countdownEl) {
        if (diff > 0) countdownEl.textContent = 'Starts in ' + formatDuration(diff);
        else countdownEl.textContent = 'Planned time passed ' + formatDuration(-diff) + ' ago';
      }
      if (diff <= 0) {
        if (startBtn) {
          startBtn.classList.remove('btn-secondary');
          startBtn.classList.add('btn-primary');
          startBtn.style.fontWeight = '700';
          startBtn.style.padding = '.65rem 1.2rem';
        }
        if (dueNote) dueNote.hidden = false;
      }
      tryAutoOpenNow(aside);
    }

    updateCountdown();
    if (tickTimer) clearInterval(tickTimer);
    tickTimer = setInterval(updateCountdown, 1000);

    var satForm = aside.querySelector('[data-start-at-time-form]');
    if (satForm) {
      satForm.addEventListener('submit', function (ev) {
        ev.preventDefault();
        var fd = new FormData(satForm);
        fetch(satForm.action, {
          method: 'POST',
          credentials: 'same-origin',
          body: fd,
        })
          .then(function (res) {
            if (!res.ok) {
              return res.text().then(function (t) {
                throw new Error(t || 'Could not update Start at time');
              });
            }
            return loadHero();
          })
          .catch(function (err) {
            var feedback = aside.querySelector('[data-hero-feedback]');
            if (feedback) feedback.textContent = err.message || 'Could not update Start at time.';
          });
      });
    }

    var cancelForm = aside.querySelector('[data-hero-cancel-form]');
    if (cancelForm) {
      cancelForm.addEventListener('submit', function (ev) {
        if (!window.confirm('Cancel this performance? It will remain recorded as cancelled.')) {
          ev.preventDefault();
        }
      });
    }

    setupAuthorPushButton(aside);
  }

  function setupAuthorPushButton(aside) {
    var btn = aside.querySelector('[data-enable-author-push]');
    if (!btn) return;
    if (!('serviceWorker' in navigator) || !('PushManager' in window) || !('Notification' in window)) {
      return;
    }
    btn.hidden = false;
    btn.addEventListener('click', function () {
      var feedback = aside.querySelector('[data-hero-feedback]');
      var csrf = aside.getAttribute('data-csrf-token') || '';
      btn.disabled = true;
      Notification.requestPermission()
        .then(function (perm) {
          if (perm !== 'granted') throw new Error('Notification permission denied.');
          return navigator.serviceWorker.register('/static/sw.js');
        })
        .then(function (reg) {
          return fetch('/api/push/vapid-public-key', { credentials: 'same-origin' }).then(function (r) {
            if (!r.ok) throw new Error('Push is not configured on the server.');
            return r.json().then(function (j) {
              var raw = atob(String(j.publicKey || '').replace(/-/g, '+').replace(/_/g, '/'));
              var key = new Uint8Array(raw.length);
              for (var i = 0; i < raw.length; i++) key[i] = raw.charCodeAt(i);
              return reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
            });
          });
        })
        .then(function (sub) {
          var json = sub.toJSON();
          return fetch('/api/push/subscribe', {
            method: 'POST',
            credentials: 'same-origin',
            headers: { 'content-type': 'application/json' },
            body: JSON.stringify({
              endpoint: json.endpoint,
              p256dh: json.keys && json.keys.p256dh,
              auth: json.keys && json.keys.auth,
              csrf_token: csrf,
              audience: 'author',
            }),
          });
        })
        .then(function (res) {
          if (feedback) {
            feedback.textContent = res && res.ok
              ? 'Author push alerts enabled for this browser (private to your author account).'
              : 'Could not register author push alerts.';
          }
          btn.disabled = false;
        })
        .catch(function (err) {
          if (feedback) feedback.textContent = 'Author push setup failed: ' + (err && err.message ? err.message : String(err));
          btn.disabled = false;
        });
    });
  }

  function loadHero() {
    var slot = document.querySelector('[data-hero-slot]');
    if (!slot) return Promise.resolve();
    var url = slot.getAttribute('data-hero-url') || '/author/upcoming-hero';
    return fetch(url, { credentials: 'same-origin', cache: 'no-store' })
      .then(function (res) {
        if (!res.ok) return '';
        return res.text();
      })
      .then(function (html) {
        // Only inject our own fragment — never a redirected login page after session expiry.
        if (!html || html.indexOf('data-upcoming-hero-fragment') === -1) return;
        slot.innerHTML = html;
        var aside = slot.querySelector('aside[data-upcoming-hero]');
        if (aside) bindHero(aside);
      })
      .catch(function () {});
  }

  function init() {
    loadHero();
    // Periodic reconciliation handles background-tab timer throttling and hero updates.
    if (autoCheckTimer) clearInterval(autoCheckTimer);
    autoCheckTimer = setInterval(function () {
      var slot = document.querySelector('[data-hero-slot]');
      if (!slot) return;
      var aside = slot.querySelector('aside[data-upcoming-hero]');
      if (aside && aside.getAttribute('data-start-at-time') === 'true') {
        tryAutoOpenNow(aside);
      }
    }, 5000);
    document.addEventListener('visibilitychange', function () {
      if (document.visibilityState === 'visible') {
        loadHero();
      }
    });
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
})();
