// Gives the chat model a tool. Asks for no system access.
import { View, div } from "gpui-kit";
import { v_flex } from "gpui-base";
import { register, next_call, finish } from "forge-tools";

register({
  name: "roll",
  description: "Roll a six-sided die. Call this whenever the user asks for a dice roll or a random number from 1 to 6.",
  input_schema: { type: "object", properties: {} },
});

export default class Dice extends View {
  init(_props, cx) {
    this.rolls = [];
    // Wait for the model to call the tool, answer, and wait again. The task's
    // own `cx` stays valid across each wait, so it can redraw the panel.
    cx.spawn(async (cx) => {
      for (;;) {
        const call = await next_call();
        try {
          const value = 1 + Math.floor(Math.random() * 6);
          this.rolls = [...this.rolls, value];
          cx.notify();
          finish(call.id, `Rolled a ${value}.`, false);
        } catch (error) {
          finish(call.id, String(error), true);
        }
      }
    });
  }

  render(cx) {
    return v_flex()
      .size_full()
      .p(24)
      .gap(12)
      .text_color(cx.theme().colors.foreground)
      .child(div().text_lg().child("Dice"))
      .child(div().child("Provides the chat tool plugin__dice__roll."))
      .child(div().child(this.rolls.length === 0 ? "No rolls yet." : `Rolls so far: ${this.rolls.join(", ")}`));
  }
}
