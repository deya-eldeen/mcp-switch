import js from "@eslint/js";
import globals from "globals";
import reactHooks from "eslint-plugin-react-hooks";
import tseslint from "typescript-eslint";

const DIALOG_MESSAGE = "Not shown by the macOS WebView. Use useConfirm from src/Confirm.tsx.";

export default tseslint.config(
  { ignores: ["dist", "node_modules", "target", "src-tauri"] },
  {
    files: ["**/*.{ts,tsx}"],
    extends: [js.configs.recommended, ...tseslint.configs.recommended],
    languageOptions: { ecmaVersion: 2022, globals: globals.browser },
    plugins: { "react-hooks": reactHooks },
    rules: {
      "react-hooks/rules-of-hooks": "error",
      "react-hooks/exhaustive-deps": "warn",
      // The macOS WebView does not show JavaScript dialogs: confirm() returns
      // false without asking. Use useConfirm from src/Confirm.tsx instead.
      "no-restricted-globals": ["error",
        { name: "alert", message: DIALOG_MESSAGE },
        { name: "confirm", message: DIALOG_MESSAGE },
        { name: "prompt", message: DIALOG_MESSAGE },
      ],
      "no-restricted-properties": ["error",
        { object: "window", property: "alert", message: DIALOG_MESSAGE },
        { object: "window", property: "confirm", message: DIALOG_MESSAGE },
        { object: "window", property: "prompt", message: DIALOG_MESSAGE },
      ],
    },
  },
);
