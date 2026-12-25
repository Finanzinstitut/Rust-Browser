((auto, user, pass) => {
    const visible = e => e.offsetWidth > 0 && e.offsetHeight > 0 && !e.disabled && !e.readOnly;
    const set = (e, v) => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(e, v);
        for (const t of ['input', 'change']) e.dispatchEvent(new Event(t, { bubbles: true }));
    };
    const run = () => {
        const pws = [...document.querySelectorAll('input[type="password"]')].filter(visible), pw = pws[0];
        const users = [...(pw?.form ?? document).querySelectorAll(
            'input[autocomplete~="username"],input[type="email"],input[type="text"],input[type="tel"],input:not([type])')].filter(visible);
        const named = users.find(e => e.type === 'email' || /username|email/.test(e.autocomplete) || /user|login|e-?mail|benutzer|kennung|account/i.test(e.name + e.id + e.placeholder + (e.ariaLabel ?? '')));
        const u = pw ? users.filter(e => e.compareDocumentPosition(pw) & 4).pop() : named ?? (auto ? null : users[0]);
        if (auto) {
            // Ungefragt nur in leere Anmeldefelder: nie überschreiben, nie beim Registrieren oder Ändern.
            if (pws.length > 1 || pw?.value || /new-password/.test(pw?.autocomplete) || (u?.value && u.value !== user)) return false;
        }
        if (u && user && u.value !== user) set(u, user);
        if (pw) set(pw, pass);
        return !!(pw || u);
    };
    // Manche Seiten leeren ihre Felder beim Aufbau noch einmal.
    if (auto) setTimeout(run, 1200);
    return run();
})(__AUTO__, __USER__, __PASS__)
