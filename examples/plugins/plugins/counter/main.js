// Asks for no system access: it only draws a panel and calls the host.
import { View, div } from "gpui-kit";
import { v_flex } from "gpui-base";
import { Button } from "gpui-component";
import { app_name, log } from "forge";

export default class Counter extends View {
  init() {
    this.count = 0;
  }

  render(cx) {
    return v_flex()
      .size_full()
      .items_start()
      .p(24)
      .gap(12)
      .text_color(cx.theme().colors.foreground)
      .child(div().text_lg().child(`Counter, running inside ${app_name()}`))
      .child(div().child(`Count: ${this.count}`))
      .child(
        new Button("counter-add").label("Add one").on_click((_event, cx) => {
          this.count += 1;
          log(`counter is now ${this.count}`);
          cx.notify();
        }),
      );
  }
}
