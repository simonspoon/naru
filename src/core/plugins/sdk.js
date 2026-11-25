/*
 * window.naru for plugin frames (docs/plugins.md section 5, naru task 3024).
 *
 * Load it with <script src="/plugins/sdk.js"></script> from a plugin's UI
 * files. A classic script, no dependencies, no build step. The frame runs in
 * an opaque-origin sandbox: it cannot fetch /api or touch the app. Everything
 * goes through the app page that embeds it, over postMessage.
 *
 * Wire protocol, version 2 (custom panels speak version 1, `naru: 1`):
 *
 *   frame -> page   {naru: 2, k, id, method, params?}
 *   page  -> frame  {naru: 2, id, result}
 *                   {naru: 2, id, error: {code, message}}
 *                   {naru: 2, event, data}                  (unsolicited)
 *
 * `k` is the per-mount key the page put in this document's URL fragment
 * (`#k=<key>`); the page ignores a message without it. `id` is a number the
 * SDK counts up; a reply carries the id of its request.
 *
 * A method starting `naru.` is the page's own. Anything else is forwarded to
 * the plugin process as `ui.call` and its answer comes back as the result.
 *
 *   naru.hello       params {}                -> {surface, route, theme}
 *                    Sent once when this script runs, again after a reload.
 *                    surface: "page" | "panel" | "embed"; route: the part of
 *                    the hash after #/p/<id>/, percent-decoded ("" for a panel); theme: the
 *                    --naru-* variables as {name: value}.
 *   naru.setRoute    {route: string}          -> null   (page: replaces the hash)
 *   naru.navigate    {hash: string}           -> null   (must start with "#/")
 *   naru.setContext  {label?, detail?}        -> null   (what the live voice sees)
 *
 * Events the page pushes (after hello; never a reload):
 *
 *   route   data {route: string}     the hash changed (back button, a link)
 *   theme   data {vars: {name: value}}  the app's theme changed
 *
 * Errors: `{code, message}`. The page uses `usage` for a bad request,
 * `unavailable` when the plugin is down, `forbidden` when the plugin has not
 * been approved for what the call needs, `cancelled`, and passes the
 * plugin's own codes through.
 *
 * window.naru:
 *   ready               Promise, resolves with naru once hello has answered.
 *   surface, route, theme   as of the last hello or event; undefined before it.
 *   call(method, params)    Promise; rejects with an Error carrying .code.
 *   onRoute(fn)         fn(route) on every route event; returns an unsubscribe.
 *   setRoute(rest)      sets naru.route now and tells the page.
 *   navigate(hash)      asks the app to go to an app address, e.g. "#/projects/3".
 *   onTheme(fn)         fn(vars) on every theme event; returns an unsubscribe.
 *   setContext({label, detail})   reports what this view shows.
 *
 * The theme variables (--naru-bg, --naru-fg, --naru-accent, ...) are also set
 * on <html> as they arrive, so plain CSS using var(--naru-fg) follows the app.
 */
(function () {
  'use strict'
  if (window.naru) return

  var keyMatch = /[#&]k=([^&]*)/.exec(window.location.hash)
  var key = keyMatch ? decodeURIComponent(keyMatch[1]) : null
  var pending = {}
  var seq = 0
  var routeListeners = []
  var themeListeners = []

  function fail(code, message) {
    var e = new Error(message)
    e.code = code
    return e
  }

  function request(method, params) {
    return new Promise(function (resolve, reject) {
      if (key === null) {
        reject(fail('forbidden', 'this document was not loaded by the Naru page (no #k= key)'))
        return
      }
      var id = ++seq
      pending[id] = { resolve: resolve, reject: reject }
      parent.postMessage({ naru: 2, k: key, id: id, method: method, params: params }, '*')
    })
  }

  function applyTheme(vars) {
    naru.theme = vars
    var style = document.documentElement.style
    for (var name in vars) {
      if (Object.prototype.hasOwnProperty.call(vars, name) && name.indexOf('--naru-') === 0) {
        style.setProperty(name, String(vars[name]))
      }
    }
  }

  function emit(list, value) {
    list.slice().forEach(function (fn) {
      try {
        fn(value)
      } catch (e) {
        if (window.console) console.error(e)
      }
    })
  }

  function listen(list, fn) {
    list.push(fn)
    return function () {
      var i = list.indexOf(fn)
      if (i !== -1) list.splice(i, 1)
    }
  }

  window.addEventListener('message', function (e) {
    var d = e.data
    if (e.source !== parent || !d || d.naru !== 2) return
    if (typeof d.event === 'string') {
      var data = d.data || {}
      if (d.event === 'route' && typeof data.route === 'string') {
        naru.route = data.route
        emit(routeListeners, data.route)
      } else if (d.event === 'theme' && data.vars && typeof data.vars === 'object') {
        applyTheme(data.vars)
        emit(themeListeners, data.vars)
      }
      return
    }
    if (!Object.prototype.hasOwnProperty.call(pending, d.id)) return
    var p = pending[d.id]
    delete pending[d.id]
    if (d.error) p.reject(fail(d.error.code, d.error.message))
    else p.resolve(d.result)
  })

  var naru = {
    surface: undefined,
    route: undefined,
    theme: undefined,
    call: function (method, params) {
      return request(String(method), params)
    },
    onRoute: function (fn) {
      return listen(routeListeners, fn)
    },
    setRoute: function (rest) {
      naru.route = String(rest).replace(/^\/+/, '')
      return request('naru.setRoute', { route: String(rest) }).then(function () {})
    },
    navigate: function (hash) {
      return request('naru.navigate', { hash: String(hash) }).then(function () {})
    },
    onTheme: function (fn) {
      return listen(themeListeners, fn)
    },
    setContext: function (ctx) {
      ctx = ctx || {}
      return request('naru.setContext', { label: ctx.label, detail: ctx.detail }).then(function () {})
    },
  }

  naru.ready = request('naru.hello', {}).then(function (hello) {
    naru.surface = hello.surface
    naru.route = hello.route
    applyTheme(hello.theme || {})
    return naru
  })
  // A frame with no key never gets an answer; do not leave that rejection unhandled.
  naru.ready.catch(function () {})

  window.naru = naru
})()
