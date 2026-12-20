//! Story layers and characters end to end: `<layer>` and `<char>` tags reach the scene without blocking the script,
//! `<layerwait>` holds the script until their tweens end, and a character's new expression cross-fades over the old.

use engine::{Engine, MaskError, Pictures};
use format::exec::{Exec, Function, Label};
use gfx::{Source, TextureId};
use scene::{Content, Layer, Tile, Tween};
use trace::{Event, Sink};

/// The engine start's `normal` message frame, read before the first page; no boxes, so pages keep the default box.
const NORMAL_FRAME: &str = "<svg width='1280px' height='720px'></svg>";

const WHITE: TextureId = TextureId(0);
const STORY: TextureId = TextureId(1);
const SMILE: TextureId = TextureId(2);
const FROWN: TextureId = TextureId(3);

fn picture(texture: TextureId) -> Layer {
    Layer {
        content: Content::Picture(vec![Tile {
            texture,
            x: 0,
            y: 0,
            width: 100,
            height: 100,
            shown: [100, 100],
        }]),
        scale: [1.0; 2],
        offset: [10.0, 20.0],
        opacity: Tween::constant(1.0),
        blend: gfx::Blend::Alpha,
    }
}

struct Fixed;

impl Pictures for Fixed {
    fn screen(&mut self, path: &str) -> Result<Option<String>, String> {
        assert_eq!(path, "screen/messageframe/normal.svg");
        Ok(Some(NORMAL_FRAME.to_owned()))
    }

    fn picture(&mut self, name: &str) -> Result<Option<Layer>, String> {
        assert_eq!(name, "p");
        Ok(Some(picture(STORY)))
    }

    fn mask(&mut self, name: &str) -> Result<Option<scene::Mask>, MaskError> {
        Err(MaskError::Failed(format!("no mask {name}")))
    }

    fn chara(
        &mut self,
        name: &str,
        dress: &str,
        expression: &str,
    ) -> Result<Option<Layer>, String> {
        assert_eq!((name, dress), ("a", "d"), "an empty dr keeps the dress");
        Ok(Some(picture(if expression == "smile" {
            SMILE
        } else {
            FROWN
        })))
    }
}

#[derive(Default)]
struct Tags(Vec<String>);

impl Sink for Tags {
    fn event(&mut self, event: &Event<'_>) {
        if let Event::Tag { name, .. } = event {
            self.0.push((*name).to_owned());
        }
    }
}

/// `main`: a character at the left, a story layer faded in over 300 ms, `<layerwait>`, then the character's next
/// expression, then the end.
fn exec() -> Exec {
    let tags = [
        "<char na='a' dr='d' ex='smile' pl='l' tm='100'>",
        "<layer id='1' src='p' position='50,0' opacity='0'>",
        "<layer id='1' opacity='1' time='300ms'>",
        "<layerwait>",
        "<char na='a' dr='' ex='frown' pl='' tm='100'>",
    ];
    let mut data = Vec::new();
    let mut code = Vec::new();
    for tag in tags {
        let offset = u16::try_from(data.len()).unwrap();
        data.extend(tag.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        code.push(0x0A);
        code.extend(offset.to_le_bytes());
        code.extend([0x04, 0, 1, 0x0E]);
    }
    code.push(0x05);
    Exec {
        variables: Vec::new(),
        memory_size: 16,
        functions: vec![Function {
            name: "tag".into(),
            id: 0,
            offset: 0,
        }],
        labels: vec![Label {
            name: "main".into(),
            offset: 0,
        }],
        data,
        code,
        message_index: Vec::new(),
        messages: Vec::new(),
    }
}

fn textures(list: &gfx::DrawList) -> Vec<(TextureId, f32, f32)> {
    list.passes[0]
        .quads
        .iter()
        .filter_map(|quad| match quad.source {
            Source::Texture(texture) => Some((texture, quad.corners[0][0].round(), quad.colour[3])),
            Source::Capture(_) => None,
        })
        .collect()
}

#[test]
fn layers_and_characters_draw_and_layerwait_holds_the_script() {
    let exec = exec();
    let mut engine = Engine::new(&exec, Vec::new(), WHITE).unwrap();
    let mut tags = Tags::default();

    let first = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0, ["char", "layer", "layer", "layerwait"]);
    assert_eq!(engine.missing, []);
    // The story layer is drawn under the character and starts transparent, so only the character shows, at
    // opacity 0 on its first frame: page x 200 is 1.2 * (200 - 400) display pixels left of its picture's own place.
    assert_eq!(textures(&first), []);
    assert_eq!(engine.scene.layers.len(), 2);
    let character = &engine.scene.layers[1];
    assert!((character.offset[0] - (10.0 - 240.0)).abs() < 1e-3);

    // 300 ms is frame 9: the script waits until then.
    for frame in 1..9 {
        engine.step(&mut tags, &mut Fixed).unwrap();
        assert_eq!(tags.0.len(), 4, "frame {frame}");
    }
    let resumed = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(tags.0.len(), 5);
    assert_eq!(engine.end, Some(engine::End::Script));
    // The story layer moved by position 50 (1.2 * 50 display pixels), fully shown; the new expression starts its
    // fade over the old one.
    assert_eq!(
        textures(&resumed),
        [(STORY, 70.0, 1.0), (SMILE, 10.0 - 240.0, 1.0)]
    );

    // 100 ms later the old expression is gone.
    for _ in 0..3 {
        engine.step(&mut tags, &mut Fixed).unwrap();
    }
    let settled = engine.step(&mut tags, &mut Fixed).unwrap();
    assert_eq!(
        textures(&settled),
        [(STORY, 70.0, 1.0), (FROWN, 10.0 - 240.0, 1.0)]
    );
}
