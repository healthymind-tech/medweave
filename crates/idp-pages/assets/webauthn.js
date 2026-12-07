/*
 * WebAuthn ceremonies of the built-in authorization server's hosted pages.
 * A form with data-webauthn="get|create" carries the options (JSON, binary
 * members base64url) in data-webauthn-options; the button with
 * data-webauthn-start runs navigator.credentials and posts the result in
 * the form's hidden fields (base64url). No framework, no inline script.
 */
(function () {
  "use strict";
  function b64uToBuf(s) {
    s = s.replace(/-/g, "+").replace(/_/g, "/");
    while (s.length % 4) s += "=";
    var bin = atob(s), out = new Uint8Array(bin.length);
    for (var i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out.buffer;
  }
  function bufToB64u(buf) {
    var bytes = new Uint8Array(buf), s = "";
    for (var i = 0; i < bytes.length; i++) s += String.fromCharCode(bytes[i]);
    return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  }
  function set(form, name, value) {
    var f = form.querySelector('input[name="' + name + '"]');
    if (f) f.value = value;
  }
  function run(form) {
    var mode = form.getAttribute("data-webauthn");
    var msg = form.querySelector(".ds-auth-msg");
    if (!window.PublicKeyCredential || !navigator.credentials) {
      if (msg) msg.textContent = form.getAttribute("data-msg-unsupported") || "";
      return;
    }
    var o = JSON.parse(form.getAttribute("data-webauthn-options"));
    o.challenge = b64uToBuf(o.challenge);
    if (mode === "create") {
      o.user.id = b64uToBuf(o.user.id);
      (o.excludeCredentials || []).forEach(function (c) { c.id = b64uToBuf(c.id); });
      navigator.credentials.create({ publicKey: o }).then(function (cred) {
        set(form, "client_data", bufToB64u(cred.response.clientDataJSON));
        set(form, "attestation", bufToB64u(cred.response.attestationObject));
        form.submit();
      }).catch(function (e) { if (msg) msg.textContent = String(e && e.message || e); });
    } else {
      (o.allowCredentials || []).forEach(function (c) { c.id = b64uToBuf(c.id); });
      navigator.credentials.get({ publicKey: o }).then(function (cred) {
        set(form, "credential_id", bufToB64u(cred.rawId));
        set(form, "client_data", bufToB64u(cred.response.clientDataJSON));
        set(form, "authenticator_data", bufToB64u(cred.response.authenticatorData));
        set(form, "signature", bufToB64u(cred.response.signature));
        form.submit();
      }).catch(function (e) { if (msg) msg.textContent = String(e && e.message || e); });
    }
  }
  document.addEventListener("click", function (ev) {
    var b = ev.target.closest && ev.target.closest("[data-webauthn-start]");
    if (!b) return;
    ev.preventDefault();
    run(b.closest("form"));
  });
})();
