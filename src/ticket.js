// Runs in Roblox's own page, in the browser that the login was made in (login.rs). The same as Roxtra's src/features/servers/launch/ticket.ts.
(async () => {
    const at = document.querySelector('meta[name="hardware-backed-authentication-data"]')?.dataset ?? {};
    const { hbaIndexedDbName: name, hbaIndexedDbObjStoreName: store, hbaIndexedDbKeyName: entry } = at;
    const answer = (r) => new Promise((go) => { r.onsuccess = r.onerror = () => go(r.error ? null : r.result); });
    // The key that Roblox has tied this login to, if it did
    const key = await (async () => {
        if (!name || !store || !entry || !(await indexedDB.databases()).some((d) => d.name === name)) return null; // opening would make it
        const db = await answer(indexedDB.open(name));
        try { return (await answer(db.transaction(store).objectStore(store).get(entry)))?.privateKey ?? null; } catch { return null; } finally { db?.close(); }
    })();
    const utf8 = (s) => new TextEncoder().encode(s), base64 = (b) => btoa(String.fromCharCode(...new Uint8Array(b)));
    const signed = async (method, url, body, headers = {}) => {
        if (key) {
            const hash = base64(await crypto.subtle.digest("SHA-256", utf8(body ?? ""))), time = Math.floor(Date.now() / 1000), rest = `|${time}|${url}|${method}`;
            const proofs = await Promise.all([hash + rest, rest].map((s) => crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, key, utf8(s))));
            headers["x-bound-auth-token"] = ["v1", hash, time, ...proofs.map(base64)].join("|");
        }
        return fetch(url, { method, credentials: "include", cache: "no-store", headers, ...(body !== undefined && { body }) });
    };
    const sure = await signed("GET", "https://auth.roblox.com/v1/client-assertion/").then((r) => r.ok ? r.json() : {}).catch(() => ({}));
    const body = JSON.stringify(sure.clientAssertion ? { clientAssertion: sure.clientAssertion } : {}), json = { "content-type": "application/json" };
    const ask = (more) => signed("POST", "https://auth.roblox.com/v1/authentication-ticket", body, { ...json, ...more });
    let r = await ask({});
    const csrf = r.status === 403 && r.headers.get("x-csrf-token");
    if (csrf) r = await ask({ "x-csrf-token": csrf }); // once: a second 403 is a no
    return (r.ok && r.headers.get("rbx-authentication-ticket")?.trim()) || "";
})()
