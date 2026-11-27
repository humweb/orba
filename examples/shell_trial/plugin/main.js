// A plugin panel written in JavaScript and mounted inside a Rust Forge app.
import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { Button } from "gpui-component";
import { readFile } from "fs/promises";
// Functions the Rust host chose to expose. Nothing else of the host is reachable.
import { app_name, count, log } from "forge";

export default class Panel extends View {
  init() {
    this.clicks = 0;
    this.file_access = "not tried";
  }

  log_to_host(cx) {
    this.clicks += 1;
    log(`plugin click ${this.clicks}`);
    cx.notify();
  }

  try_file(cx) {
    cx.spawn(async (cx) => {
      try {
        await readFile("/etc/hosts", "utf8");
        this.file_access = "READ SUCCEEDED";
      } catch (error) {
        this.file_access = `refused: ${error.message}`;
      }
      cx.notify();
    });
  }

  render(cx) {
    const colors = cx.theme().colors;
    return v_flex()
      .size_full()
      .p(16)
      .gap(12)
      .text_color(colors.foreground)
      .child(div().text_lg().child(`JavaScript panel in ${app_name()}`))
      .child(div().child(`Host counter, read from Rust: ${count()}`))
      .child(div().child(`Clicks counted in JavaScript: ${this.clicks}`))
      .child(
        h_flex()
          .gap(8)
          .child(new Button("plugin-log").label("Log to host").on_click((_event, cx) => this.log_to_host(cx)))
          .child(new Button("plugin-file").label("Read /etc/hosts").on_click((_event, cx) => this.try_file(cx))),
      )
      .child(div().text_sm().text_color(colors.muted_foreground).child(`File access: ${this.file_access}`));
  }
}
