((user, pass) => {
    const visible = e => e.offsetWidth > 0 && e.offsetHeight > 0 && !e.disabled && !e.readOnly;
    const set = (e, v) => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(e, v);
        for (const t of ['input', 'change']) e.dispatchEvent(new Event(t, { bubbles: true }));
    };
    const pw = [...document.querySelectorAll('input[type="password"]')].find(visible);
    const users = [...(pw?.form ?? document).querySelectorAll(
        'input[autocomplete~="username"],input[type="email"],input[type="text"],input[type="tel"],input:not([type])')].filter(visible);
    const u = pw ? users.filter(e => e.compareDocumentPosition(pw) & 4).pop() : users[0];
    if (u && user) set(u, user);
    if (pw) set(pw, pass);
    return !!(pw || u);
})(__USER__, __PASS__)
