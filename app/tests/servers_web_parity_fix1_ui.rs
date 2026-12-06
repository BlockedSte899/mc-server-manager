//! WP1–3: coordinates, not just correct component dimensions/accessible values.
#[path = "../examples/support/gallery.rs"]
mod gallery;
use i_slint_backend_testing::ElementHandle;
use mc_server_manager_lib::{AppWindow, Nav, ServersModel};
use slint::{ComponentHandle, Model};

fn element(app: &AppWindow, id: &str) -> ElementHandle {
    ElementHandle::find_by_element_id(app, id)
        .next()
        .unwrap_or_else(|| panic!("missing {id}"))
}
fn child(parent: &ElementHandle, id: &str) -> ElementHandle {
    parent
        .query_descendants()
        .match_id(id)
        .find_first()
        .unwrap_or_else(|| panic!("missing child {id}"))
}
fn near(failures: &mut Vec<String>, label: &str, actual: f32, expected: f32) {
    if (actual - expected).abs() > 0.1 {
        failures.push(format!("{label}: actual {actual}, expected {expected}"));
    }
}

#[test]
fn servers_child_origins_metrics_divider_and_outer_edges_match_reference() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    slint::spawn_local(async {
        let app=AppWindow::new().unwrap();gallery::wire_view_only(&app);app.show().unwrap();
        for preset in ["servers-reference","servers-reference-stopped"] {for lang in ["ru","en"] {for theme in ["kanagawa","light","dark"] {for (w,h,columns) in [(940.,620.,2),(1280.,820.,3),(1291.,975.,3),(1536.,820.,4)] {
            app.global::<Nav>().set_current_screen("import".into());element(&app,"ImportScreen::back").size();
            gallery::show(&app,preset,lang,theme=="light").unwrap();gallery::palette_named(&app,theme);
            // Retain handles before clipping. Subsequent positions are measured
            // at actual supported sizes, with ordinary wheel to reset the view.
            app.window().set_size(slint::LogicalSize::new(w,2400.));
            let rows=ElementHandle::find_by_element_type_name(&app,"ServerCard").collect::<Vec<_>>();assert_eq!(rows.len(),20);
            for (index,row) in rows.iter().enumerate() {let model=app.global::<ServersModel>().get_items().row_data(index).unwrap();
                let expected=(if model.is_proxy {"velocity".to_string()} else {format!("mc {}",model.mc_version)})+&if model.loader_version.is_empty(){String::new()}else{format!(" · {}",model.loader_version)};
                assert_eq!(row.accessible_description().unwrap(),expected);
                if preset.ends_with("-stopped") {assert_eq!(model.status,"stopped");assert_eq!(child(row,"ServerCard::cpu").accessible_value().unwrap(),"—");assert_eq!(child(row,"ServerCard::memory").accessible_value().unwrap(),"—");}
            }
            if preset.ends_with("-stopped") {let rows=app.global::<ServersModel>().get_items();assert_eq!(rows.row_data(0).unwrap().mc_version,"1.20.4");assert_eq!(rows.row_data(1).unwrap().mc_version,"26.2");assert_eq!(rows.row_data(2).unwrap().loader_version,"0.20.1");assert_eq!(rows.row_data(12).unwrap().name,"server");}
            let parts=rows.iter().map(|row| {
                let body=child(row,"ServerCard::body");let footer=child(row,"ServerCard::footer");
                // The three decorative rectangles existed unnamed pre-fix.
                // Identify by exact shape and demand uniqueness, allowing RED
                // evidence against that unchanged source (not missing IDs).
                let decorations=footer.query_descendants().match_type_name("Rectangle").find_all();
                let find=|height: f32| {let matching=decorations.iter().filter(|e|(e.size().height-height).abs()<0.1).collect::<Vec<_>>();assert_eq!(matching.len(),1);matching[0].clone()};
                let metrics=["players","cpu","memory"].map(|n| {
                    let metric=child(row,&format!("ServerCard::{n}"));
                    let glyph=metric.query_descendants().match_inherits("UiIcon").find_first().unwrap();
                    let caption=child(&metric,"Metric::caption");(metric,glyph,caption)
                });
                let actions=["start-stop","restart","manage","delete"].into_iter().filter_map(|name| row.query_descendants().match_id(format!("ServerCard::{name}")).find_first()).map(|action| {let glyph=child(&action,"IconButton::glyph");let caption=child(&action,"IconButton::caption");(action,glyph,caption)}).collect::<Vec<_>>();
                (body,footer,find(49.),find(12.),find(1.),child(row,"ServerCard::identity"),child(row,"ServerCard::stats"),child(row,"ServerCard::dot"),child(row,"ServerCard::status-text"),metrics,child(row,"ServerCard::focus"),child(row,"ServerCard::area"),child(row,"ServerCard::avatar"),actions)
            }).collect::<Vec<_>>();
            app.window().set_size(slint::LogicalSize::new(w,h));let grid=element(&app,"ServersScreen::grid");grid.scroll(0.,100000.);
            let mut failures=Vec::new();
            near(&mut failures,"first card x",rows[0].absolute_position().x,20.);
            near(&mut failures,"first card y",rows[0].absolute_position().y,92.);
            let last=&rows[columns-1];near(&mut failures,"last column right",last.absolute_position().x+last.size().width,w-20.);
            near(&mut failures,"grid x/header left",grid.absolute_position().x,element(&app,"ServersScreen::header").absolute_position().x);
            let header=element(&app,"ServersScreen::header");near(&mut failures,"header top",header.absolute_position().y,24.);near(&mut failures,"header height",header.size().height,48.);
            near(&mut failures,"New Server y",element(&app,"ServersScreen::new-server").absolute_position().y,29.);
            near(&mut failures,"Settings y",element(&app,"ServersScreen::settings").absolute_position().y,31.);
            for removed in ["ServersScreen::new-proxy","ServersScreen::import"] {assert!(ElementHandle::find_by_element_id(&app,removed).next().is_none());}
            let width=(w-40.-16.*(columns-1) as f32)/columns as f32;
            for (index,(row,(body,footer,background,cap,divider,identity,stats,dot,status,metrics,focus,area,avatar,actions))) in rows.iter().zip(&parts).enumerate() {
                let p=row.absolute_position();let f=footer.absolute_position();let b=body.absolute_position();
                let prefix=format!("card {index}");
                near(&mut failures,&format!("{prefix} width"),row.size().width,width);
                near(&mut failures,&format!("{prefix} x"),p.x,20.+(index%columns) as f32*(width+16.));
                near(&mut failures,&format!("{prefix} body x"),b.x,p.x);near(&mut failures,&format!("{prefix} body y"),b.y,p.y);
                near(&mut failures,&format!("{prefix} body height"),body.size().height,100.);
                for (name,e,height) in [("focus",focus,150.),("area",area,100.)] {near(&mut failures,&format!("{prefix} {name} x"),e.absolute_position().x,p.x);near(&mut failures,&format!("{prefix} {name} y"),e.absolute_position().y,p.y);near(&mut failures,&format!("{prefix} {name} height"),e.size().height,height);}
                near(&mut failures,&format!("{prefix} avatar x"),avatar.absolute_position().x,p.x+16.);near(&mut failures,&format!("{prefix} avatar y"),avatar.absolute_position().y,p.y+16.);
                near(&mut failures,&format!("{prefix} footer x"),f.x,p.x);near(&mut failures,&format!("{prefix} footer y"),f.y,p.y+100.);
                near(&mut failures,&format!("{prefix} footer height"),footer.size().height,50.);
                for (name,e) in [("background",background),("cap",cap),("divider",divider)] {near(&mut failures,&format!("{prefix} {name} x"),e.absolute_position().x,f.x+1.);near(&mut failures,&format!("{prefix} {name} y"),e.absolute_position().y,f.y);}
                near(&mut failures,&format!("{prefix} identity x"),identity.absolute_position().x,p.x+16.);near(&mut failures,&format!("{prefix} identity y"),identity.absolute_position().y,p.y+16.);
                near(&mut failures,&format!("{prefix} stats y"),stats.absolute_position().y,p.y+64.);
                if stats.absolute_position().y+stats.size().height>f.y+0.1 {failures.push(format!("{prefix} stats bottom {} penetrates footer {f:?}",stats.absolute_position().y+stats.size().height));}
                near(&mut failures,&format!("{prefix} dot/text centers"),dot.absolute_position().y+4.,status.absolute_position().y+status.size().height/2.);
                near(&mut failures,&format!("{prefix} dot/text gap"),status.absolute_position().x,dot.absolute_position().x+14.);
                near(&mut failures,&format!("{prefix} status right"),status.absolute_position().x+status.size().width,p.x+row.size().width-16.);
                for (metric,glyph,caption) in metrics {
                    let m=metric.absolute_position();let g=glyph.absolute_position();let c=caption.absolute_position();
                    near(&mut failures,&format!("{prefix} metric glyph x"),g.x,m.x);near(&mut failures,&format!("{prefix} metric glyph y"),g.y,m.y+2.5);
                    near(&mut failures,&format!("{prefix} metric caption x"),c.x,m.x+19.);near(&mut failures,&format!("{prefix} metric caption y"),c.y,m.y);
                    if g.x+glyph.size().width+6.>c.x+0.1 {failures.push(format!("{prefix} icon right+6={} crosses caption left {}",g.x+glyph.size().width+6.,c.x));}
                }
                for (i,(action,glyph,caption)) in actions.iter().enumerate() {
                    let a=action.absolute_position();let g=glyph.absolute_position();let c=caption.absolute_position();
                    near(&mut failures,&format!("{prefix} action y"),a.y,f.y+8.);
                    near(&mut failures,&format!("{prefix} action glyph y"),g.y,a.y+(action.size().height-glyph.size().height)/2.);
                    near(&mut failures,&format!("{prefix} action glyph x"),g.x,a.x+if i==0 {12.} else {(action.size().width-glyph.size().width)/2.});
                    near(&mut failures,&format!("{prefix} action caption y"),c.y,a.y);
                    if i==0 && g.x+glyph.size().width+6.>c.x+0.1 {failures.push(format!("{prefix} Start glyph overlaps caption"));}
                    if divider.absolute_position().y+divider.size().height>a.y {failures.push(format!("{prefix} divider crosses action at {a:?}"));}
                }
            }
            eprintln!("{preset} {lang} {theme} {w}x{h}: card {:?}, body {:?}, stats {:?}, footer {:?}, cap {:?}, divider {:?}, glyph {:?}, caption {:?}, header {:?}",rows[0].absolute_position(),parts[0].0.absolute_position(),parts[0].6.absolute_position(),parts[0].1.absolute_position(),parts[0].3.absolute_position(),parts[0].4.absolute_position(),parts[0].9[0].1.absolute_position(),parts[0].9[0].2.absolute_position(),header.size());
            assert!(failures.is_empty(),"{} coordinate violations:\n{}",failures.len(),failures.join("\n"));
        }}}}
        app.hide().unwrap();slint::quit_event_loop().unwrap();
    }).unwrap();
    slint::run_event_loop().unwrap();
}
