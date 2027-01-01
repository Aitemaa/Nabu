use tiny_skia::{Path, PathBuilder};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Back,
    Forward,
    Up,
    Search,
    List,
    Grid,
    Split,
    More,
    Close,
    Plus,
    Check,
    Minus,
    Home,
    Folder,
    Desktop,
    Document,
    Download,
    Picture,
    Music,
    Video,
    Drive,
    Trash,
    History,
    Proposal,
    Shared,
    File,
    Archive,
    Code,
    Link,
    Arrow,
    Down,
}

pub const fn weight(icon: Icon) -> f32 {
    match icon {
        Icon::More => 2.6,
        Icon::Check | Icon::Minus => 2.4,
        _ => 1.6,
    }
}

/// Strokes on a grid of 24 by 24.
pub fn path(icon: Icon) -> Option<Path> {
    let mut p = PathBuilder::new();
    match icon {
        Icon::Back => {
            line(&mut p, &[(19.0, 12.0), (5.0, 12.0)]);
            line(&mut p, &[(11.0, 6.0), (5.0, 12.0), (11.0, 18.0)]);
        }
        Icon::Forward | Icon::Arrow => {
            line(&mut p, &[(5.0, 12.0), (19.0, 12.0)]);
            line(&mut p, &[(13.0, 6.0), (19.0, 12.0), (13.0, 18.0)]);
        }
        Icon::Up => {
            line(&mut p, &[(12.0, 19.0), (12.0, 5.0)]);
            line(&mut p, &[(6.0, 11.0), (12.0, 5.0), (18.0, 11.0)]);
        }
        Icon::Down => line(&mut p, &[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)]),
        Icon::Search => {
            p.push_circle(10.5, 10.5, 6.5);
            line(&mut p, &[(15.5, 15.5), (20.0, 20.0)]);
        }
        Icon::List => {
            for y in [6.0, 12.0, 18.0] {
                line(&mut p, &[(4.0, y), (4.01, y)]);
                line(&mut p, &[(8.5, y), (20.0, y)]);
            }
        }
        Icon::Grid => {
            for (x, y) in [(4.0, 4.0), (14.0, 4.0), (4.0, 14.0), (14.0, 14.0)] {
                block(&mut p, x, y, 6.0, 6.0);
            }
        }
        Icon::Split => {
            block(&mut p, 3.5, 5.0, 17.0, 14.0);
            line(&mut p, &[(12.0, 5.0), (12.0, 19.0)]);
        }
        Icon::More => {
            for x in [5.0, 12.0, 19.0] {
                line(&mut p, &[(x, 12.0), (x + 0.01, 12.0)]);
            }
        }
        Icon::Close => {
            line(&mut p, &[(6.5, 6.5), (17.5, 17.5)]);
            line(&mut p, &[(17.5, 6.5), (6.5, 17.5)]);
        }
        Icon::Plus => {
            line(&mut p, &[(12.0, 5.0), (12.0, 19.0)]);
            line(&mut p, &[(5.0, 12.0), (19.0, 12.0)]);
        }
        Icon::Check => line(&mut p, &[(5.0, 12.5), (9.5, 17.0), (19.0, 7.5)]),
        Icon::Minus => line(&mut p, &[(6.0, 12.0), (18.0, 12.0)]),
        Icon::Home => {
            line(&mut p, &[(3.5, 11.0), (12.0, 4.0), (20.5, 11.0)]);
            line(
                &mut p,
                &[(6.0, 9.5), (6.0, 20.0), (18.0, 20.0), (18.0, 9.5)],
            );
        }
        Icon::Folder | Icon::Shared => {
            line(
                &mut p,
                &[
                    (3.5, 18.5),
                    (3.5, 5.5),
                    (9.5, 5.5),
                    (11.5, 8.0),
                    (20.5, 8.0),
                    (20.5, 18.5),
                    (3.5, 18.5),
                ],
            );
            if icon == Icon::Shared {
                line(&mut p, &[(8.5, 13.2), (11.0, 15.6), (15.5, 11.2)]);
            }
        }
        Icon::Desktop => {
            block(&mut p, 3.5, 5.0, 17.0, 11.0);
            line(&mut p, &[(8.5, 20.0), (15.5, 20.0)]);
            line(&mut p, &[(12.0, 16.0), (12.0, 20.0)]);
        }
        Icon::File => page(&mut p),
        Icon::Document => {
            page(&mut p);
            line(&mut p, &[(9.0, 13.0), (15.0, 13.0)]);
            line(&mut p, &[(9.0, 16.5), (13.0, 16.5)]);
        }
        Icon::Code => {
            page(&mut p);
            line(&mut p, &[(10.5, 12.5), (8.7, 14.7), (10.5, 16.9)]);
            line(&mut p, &[(13.5, 12.5), (15.3, 14.7), (13.5, 16.9)]);
        }
        Icon::Archive => {
            page(&mut p);
            for y in [6.0, 9.0, 12.0] {
                line(&mut p, &[(9.5, y), (9.51, y)]);
            }
            block(&mut p, 8.5, 14.5, 2.5, 3.0);
        }
        Icon::Download => {
            line(&mut p, &[(12.0, 4.0), (12.0, 15.0)]);
            line(&mut p, &[(7.0, 10.5), (12.0, 15.5), (17.0, 10.5)]);
            line(&mut p, &[(4.5, 20.0), (19.5, 20.0)]);
        }
        Icon::Picture => {
            block(&mut p, 3.5, 5.0, 17.0, 14.0);
            p.push_circle(8.5, 9.7, 1.5);
            line(
                &mut p,
                &[
                    (4.5, 17.5),
                    (10.0, 13.0),
                    (12.8, 15.4),
                    (16.0, 12.0),
                    (20.0, 16.0),
                ],
            );
        }
        Icon::Music => {
            p.push_circle(7.5, 17.5, 2.6);
            p.push_circle(17.0, 15.5, 2.6);
            line(
                &mut p,
                &[(10.1, 17.5), (10.1, 6.5), (19.6, 4.5), (19.6, 15.5)],
            );
        }
        Icon::Video => {
            block(&mut p, 3.5, 5.5, 17.0, 13.0);
            line(
                &mut p,
                &[(10.0, 9.3), (10.0, 14.7), (14.8, 12.0), (10.0, 9.3)],
            );
        }
        Icon::Drive => {
            block(&mut p, 3.5, 7.0, 17.0, 10.0);
            line(&mut p, &[(7.0, 13.5), (12.0, 13.5)]);
            line(&mut p, &[(16.9, 13.5), (17.0, 13.5)]);
        }
        Icon::Trash => {
            line(&mut p, &[(4.5, 6.5), (19.5, 6.5)]);
            line(&mut p, &[(9.0, 6.5), (9.0, 4.0), (15.0, 4.0), (15.0, 6.5)]);
            line(
                &mut p,
                &[(6.5, 6.5), (7.5, 20.0), (16.5, 20.0), (17.5, 6.5)],
            );
        }
        Icon::History => {
            p.push_circle(12.0, 12.0, 8.0);
            line(&mut p, &[(12.0, 7.5), (12.0, 12.0), (15.2, 14.0)]);
        }
        Icon::Proposal => {
            line(
                &mut p,
                &[
                    (3.5, 13.5),
                    (8.5, 13.5),
                    (10.0, 16.0),
                    (14.0, 16.0),
                    (15.5, 13.5),
                    (20.5, 13.5),
                ],
            );
            line(
                &mut p,
                &[
                    (3.5, 13.5),
                    (6.5, 5.5),
                    (17.5, 5.5),
                    (20.5, 13.5),
                    (20.5, 19.0),
                    (3.5, 19.0),
                    (3.5, 13.5),
                ],
            );
        }
        Icon::Link => {
            line(&mut p, &[(8.0, 16.0), (16.5, 7.5)]);
            line(&mut p, &[(9.5, 7.0), (17.0, 7.0), (17.0, 14.5)]);
        }
    }
    p.finish()
}

fn page(p: &mut PathBuilder) {
    line(
        p,
        &[
            (5.5, 3.5),
            (14.0, 3.5),
            (18.5, 8.0),
            (18.5, 20.5),
            (5.5, 20.5),
            (5.5, 3.5),
        ],
    );
    line(p, &[(13.5, 3.8), (13.5, 8.5), (18.2, 8.5)]);
}

fn block(p: &mut PathBuilder, x: f32, y: f32, w: f32, h: f32) {
    line(p, &[(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)]);
}

fn line(path: &mut PathBuilder, points: &[(f32, f32)]) {
    for (i, &(x, y)) in points.iter().enumerate() {
        if i == 0 {
            path.move_to(x, y);
        } else {
            path.line_to(x, y);
        }
    }
}
