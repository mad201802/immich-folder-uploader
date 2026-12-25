import { type FormEvent, useState } from "react";
import { languages, t } from "../i18n";
import type { Settings } from "../types";

const PERMISSIONS = ["asset.upload", "album.read", "album.create", "albumAsset.create"];

export function Setup(props: {
  settings: Settings;
  first: boolean;
  busy: boolean;
  onLanguage: (code: string) => void;
  onSave: (address: string, key: string) => void;
}) {
  const [address, setAddress] = useState(props.settings.address);
  const [key, setKey] = useState("");

  function submit(event: FormEvent) {
    event.preventDefault();
    props.onSave(address, key);
  }

  return (
    <form className="setup" onSubmit={submit}>
      <h1>{props.first ? t.setup.welcome : t.setup.title}</h1>
      <label>
        {t.setup.address}
        <input
          value={address}
          onChange={(e) => setAddress(e.target.value)}
          aria-describedby="address-hint"
          spellCheck={false}
          required
        />
        <small id="address-hint">{t.setup.addressHint}</small>
      </label>
      <label>
        {t.setup.key}
        <input
          type="password"
          value={key}
          onChange={(e) => setKey(e.target.value)}
          placeholder={props.settings.hasKey ? t.setup.keyStored : ""}
          aria-describedby="key-hint"
          autoComplete="off"
          required={!props.settings.hasKey}
        />
        <small id="key-hint">{t.setup.keyHint}</small>
      </label>
      <details open={props.first}>
        <summary>{t.setup.how}</summary>
        <ol>
          {t.setup.howSteps.map((text) => (
            <li key={text}>{text}</li>
          ))}
        </ol>
        <p className="permissions">
          {PERMISSIONS.map((p) => (
            <code key={p}>{p}</code>
          ))}
        </p>
      </details>
      <button className="primary" disabled={props.busy}>
        {props.busy ? t.setup.testing : t.setup.save}
      </button>
      <label className="language">
        {t.setup.language}
        <select value={props.settings.language} onChange={(e) => props.onLanguage(e.target.value)}>
          <option value="">{t.setup.system}</option>
          {Object.entries(languages).map(([code, { name }]) => (
            <option key={code} value={code}>
              {name}
            </option>
          ))}
        </select>
      </label>
    </form>
  );
}
