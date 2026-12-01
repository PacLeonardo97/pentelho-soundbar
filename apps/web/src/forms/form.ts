import { createFormHook } from "@tanstack/react-form";

import { fieldContext, formContext } from "./contexts";
import { NumberInput, SelectInput, SwitchInput, TextArea, TextInput } from "./fields";
export const { useAppForm } = createFormHook({
  fieldContext,
  formContext,
  fieldComponents: { TextInput, NumberInput, SelectInput, TextArea, SwitchInput },
  formComponents: {},
});
