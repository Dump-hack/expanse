# Custom break screen CSS

Open **Settings → Break Screen → Custom CSS** and select a `.css` file up to 256 KiB. Use **Preview a break** to see the result. Expanse saves its own copy, so select the file again after editing it. **Reset** restores the built-in appearance. Custom CSS is included in settings backups and syncs across devices in a shared group. [Shared settings](Yonder_LAN_Sync_PRD_v1.2.md#fr-07-设置同步p0)

Stylesheets can embed images and fonts through `data:` URLs. Expanse rejects external files and `@import` rules. If a theme makes the visible break controls unusable, Expanse restores the built-in styles for that break.

| Selector | Element |
| --- | --- |
| `#backdrop`, `#canvas`, `#image` | Full-screen background, animation, and image |
| `#blur`, `#veil`, `#split .half` | Blurred desktop, gentle dimming layer, and split-screen halves |
| `#content`, `.title`, `.sub` | Break content, title, and description |
| `.time`, `.progress i` | Countdown and progress indicator |
| `#foot .pill` | Visible skip, end, lock, and dismiss controls |

For example, save this as `amber.css` to use warmer accents.

```css
.title {
  color: #fff3de;
}

.time,
.kind {
  color: #ffcb79;
}

.progress i {
  background: #ffcb79;
}

#foot .pill {
  border-color: #ffcb79;
}
```
