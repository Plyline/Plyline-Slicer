// SPDX-License-Identifier: AGPL-3.0-or-later
// Potwierdzenie skryptów przetwarzania końcowego przed zapisem lub wysyłką G-code.
import { ask, message } from "@tauri-apps/plugin-dialog";
import { api } from "./api";
import { t } from "./i18n.svelte";
import { MAX_LINES, scriptForDisplay } from "./scriptDisplay";

/** Czy można zapisać / wysłać G-code płyty `plate` (stan `key`): brak skryptów, skrypty już zatwierdzone albo
 *  użytkownik właśnie je potwierdził (raz dla danego tekstu skryptów). Skryptów ze znakami
 *  niewidocznymi albo zbyt długich, by je przejrzeć w oknie, nie da się tu zatwierdzić. */
export async function confirmPostProcess(plate: number, key: string): Promise<boolean> {
  const check = await api.postProcessCheck(plate, key);
  if (!check || check.approved) return true;
  const shown = scriptForDisplay(check.script);
  const title = t("Post-processing scripts");
  if (shown.hidden.length > 0) {
    await message(
      t(
        "The post-processing scripts contain invisible or control characters ({chars}), which can make the text look different from what runs. They cannot be approved – retype the scripts in the settings editor.",
        { chars: shown.hidden.join(", ") },
      ),
      { title, kind: "error" },
    );
    return false;
  }
  if (shown.tooLong) {
    await message(
      t(
        "The post-processing setting has {n} commands – too many to review in this dialog (limit {max}). Check the scripts in the settings editor, clear the field and paste or type them again to approve them.",
        { n: shown.lines, max: MAX_LINES },
      ),
      { title, kind: "error" },
    );
    return false;
  }
  const ok = await ask(
    `${t("The configuration contains post-processing scripts that were not typed in this app (they come from a system, imported or restored preset). They run programs on this computer with your permissions:")}\n\n${shown.text}\n\n${t("Run them only if you trust their source. Allow these scripts?")}`,
    {
      title,
      kind: "warning",
      okLabel: t("Allow and run"),
      cancelLabel: t("Cancel"),
    },
  );
  if (!ok) return false;
  try {
    await api.approvePostProcess(check.script);
  } catch (e) {
    await message(String(e), { title, kind: "error" });
    return false;
  }
  return true;
}
