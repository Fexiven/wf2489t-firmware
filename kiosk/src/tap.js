// When a page cancels a touchend (preventDefault), browsers send no mouse events for
// that tap. WebKitGTK still sends them (a mousedown, mouseup and click 0.1 to 1 s
// later: it decides on the click before the page has answered), so HA controls that act
// on touchend and on click, such as the sidebar menu button, act twice. Drop them.
(function () {
  if (window.top !== window) return;
  var tap = null;                                   // where and when the cancelled touchend was
  window.addEventListener('touchstart', function () { tap = null; }, true);
  window.addEventListener('touchend', function (e) {  // bubble phase: after the page's handlers
    var t = e.changedTouches[0];
    tap = e.defaultPrevented && t && !e.touches.length ? { x: t.clientX, y: t.clientY, at: performance.now() } : null;
  });
  ['mousedown', 'mouseup', 'click'].forEach(function (type) {
    window.addEventListener(type, function (e) {
      if (!tap || performance.now() - tap.at > 3000 || Math.abs(e.clientX - tap.x) > 30 ||
        Math.abs(e.clientY - tap.y) > 30) return;
      if (type === 'click') tap = null;
      e.preventDefault();
      e.stopImmediatePropagation();
    }, true);
  });
})();
