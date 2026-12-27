import { account, accountNumber, clientPlugin, dock, onlyInHome } from "@psibase/common-lib";
import { snapshotQuery } from "./snapshot";
import { editor, type Config, type Change } from "./console";
import "./style.css";

type Methods = {
  lookup: { args: { query: Uint8Array }; result: Uint8Array };
  configure: { args: Config; result: string };
  set: { args: Change; result: string };
};

const root = document.getElementById("root")!;
if (!onlyInHome()) {
  const plugin = clientPlugin<Methods, Record<string, never>>({ transport: "pssz", bytes: "binary" });
  void account.ready;
  void dock.ready
    .then((hello) => {
      if (!hello?.supervisor) throw Error("Open DNS in Home to edit your zones.");
      function bind() {
        const user = plugin.state().user;
        if (!user) {
          const button = document.createElement("button");
          button.textContent = "Sign in to edit zones";
          button.onclick = () => void account.signIn();
          root.replaceChildren(button);
          return;
        }
        editor(root, {
          async read(zone, label) {
            const query = snapshotQuery.request({ owner: { value: accountNumber(user) }, zone, label });
            const bytes = await plugin.callAs(user, "lookup", { query });
            const result = snapshotQuery.read(new Uint8Array(bytes));
            if (result.kind === "otherDefinitions")
              throw Error("DNS changed. Reload to update this app.");
            if (result.kind === "refused") throw Error(result.reason);
            if (!result.data) throw Error("Could not read this zone.");
            return result.data.snapshot;
          },
          configure: (data) => plugin.callAs(user, "configure", data),
          set: (data) => plugin.callAs(user, "set", data),
        });
      }
      plugin.onSession(bind);
      bind();
    })
    .catch((error) => {
      root.textContent = String(error);
    });
}
