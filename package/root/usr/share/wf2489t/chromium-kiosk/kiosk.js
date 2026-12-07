// No browser menu on a two-finger tap or long press. Only the menu is suppressed:
// the page still gets the event (Home Assistant's hold actions keep working).
addEventListener("contextmenu", e => e.preventDefault(), true);
