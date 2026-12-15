const nativeElements = {
  input: "Use TextField, FileInput, Slider or Switch instead of native input elements.",
  select: "Use the shared SelectField component instead of native select elements.",
  textarea: "Use the shared TextField component instead of native textarea elements.",
  dialog: "Use the shared ConfirmDialog component instead of native dialog elements.",
};

const nativeElementRestrictions = Object.entries(nativeElements).map(([element, message]) => ({
  selector: `JSXOpeningElement[name.name='${element}']`,
  message,
}));

export default [
  {
    files: ["apps/web/src/**/*.{ts,tsx}"],

    ignores: [
      "apps/web/src/components/TextField.tsx",
      "apps/web/src/components/SelectField.tsx",
      "apps/web/src/components/Switch.tsx",
      "apps/web/src/components/Slider.tsx",
      "apps/web/src/components/FileInput.tsx",
      "apps/web/src/components/ConfirmDialog.tsx",
    ],

    rules: {
      "no-restricted-syntax": ["error", ...nativeElementRestrictions],
    },
  },

  {
    files: ["apps/web/src/**/*.{ts,tsx}"],

    rules: {
      "no-restricted-globals": [
        "error",
        {
          name: "confirm",
          message:
            "Use the shared ConfirmDialog component instead of browser confirmation prompts.",
        },
      ],

      "no-restricted-properties": [
        "error",
        {
          object: "window",
          property: "confirm",
          message: "Use the shared ConfirmDialog component instead of window.confirm().",
        },
        {
          object: "globalThis",
          property: "confirm",
          message: "Use the shared ConfirmDialog component instead of globalThis.confirm().",
        },
        {
          object: "self",
          property: "confirm",
          message: "Use the shared ConfirmDialog component instead of self.confirm().",
        },
      ],
    },
  },
];
