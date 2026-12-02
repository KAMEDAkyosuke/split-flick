# split-flick

[steamos-jp-ime](https://github.com/KAMEDAkyosuke/steamos-jp-ime) の split-flick（左手で行、右手でフリック）入力を iPhone で練習するタイピングゲームです。

## 遊び方

iPhone を横に持ち、両手の親指で入力します。

左右のパッドは Steam Controller（34.5mm 角）または Steam Deck（32.5mm 角）のトラックパッドと同じ大きさで、どの機種でも縮めずに表示します。パッドは画面の左右の端から 16.5mm、下端から 3mm に置き、残りの上の部分に文字やボタンを出します。上の部分に入りきらない画面では、パッドを半透明にしてその下に回します。split-flick と同じく、左パッドは中央 50% にキーを割り当て、その外側は端のキーとして扱います。右パッドはパッド幅の 12% より短い動きをタップとみなします。画面の密度（ppi）は機種の識別子（`iPhone19,4` など）から Apple の仕様値を引きます。iPhone Duo は表示中の画面（内側 430ppi・外側 460ppi）を解像度で見分けます。表にない機種は解像度から推定し、それでもわからなければ 460ppi とします。

- **左半分**: 3×4 のキー（あ か さ / た な は / ま や ら / ゛゜小 わ 、。）を触って行を選びます。指を離しても選んだ行はそのままです。
- **右半分**: フリックで段を選びます。タップ あ・← い・↑ う・→ え・↓ お。指を離したときに入力されます。
- **濁点・半濁点・小文字・長音**: 文字を打ってから「゛゜小」キーで付けます（タップ ゛・← ゜・↑ 小・→ ー）。

ひらがなの単語を60秒間打ち、正しく打てた文字数を競います。ガイド表示をオンにすると、次に触るキーと方向が黄色で示されます。

## ビルド

iOS 27 以上が対象で、Xcode 27 以降が必要です。

```sh
brew install xcodegen
xcodegen generate
open SplitFlick.xcodeproj
```

テスト:

```sh
xcodebuild -scheme SplitFlick -destination 'platform=iOS Simulator,name=iPhone 18 Pro' test
```
