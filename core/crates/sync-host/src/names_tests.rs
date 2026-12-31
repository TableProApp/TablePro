use tablepro_sync::api::DeviceRowId;
use uuid::Uuid;

// The key sheets name each key device by the account's row that holds it, this Mac's by its own row; a key device no
// row holds keeps no row, which the Mac shows as removed with its keys not changed yet, under the name of the row that
// asked for it when this Mac approved it.
#[test]
fn a_key_device_takes_the_name_platform_and_row_of_the_row_that_holds_it() {
    use tablepro_keys::encoding::KeyDeviceId;
    use tablepro_sync::api::key_flows::AccountDevice;

    let (mine, other, gone) = (
        KeyDeviceId(Uuid::from_u128(1)),
        KeyDeviceId(Uuid::from_u128(2)),
        KeyDeviceId(Uuid::from_u128(3)),
    );
    let row = |id: &str, name: &str, key_device: Option<KeyDeviceId>| tablepro_account::Device {
        id: id.to_owned(),
        machine_id: "0".repeat(64),
        platform: "macos".to_owned(),
        name: name.to_owned(),
        app_version: "1.0.0".to_owned(),
        os_version: "26.1".to_owned(),
        last_seen_at: chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
        licensed_at: None,
        offline_until: None,
        key_device: key_device.map(KeyDeviceId::to_wire),
        this_device: false,
    };
    let rows = super::DeviceRows::of(vec![
        row("dev_a", "Lab (a)", None),
        row("dev_b", "Lab (b)", Some(other)),
        row("dev_c", "Lab (c)", None),
    ]);
    let key = |key_device, device: Option<&str>, requested_by: Option<&str>| AccountDevice {
        key_device,
        device: device.map(|id| DeviceRowId(id.to_owned())),
        requested_by: requested_by.map(|id| DeviceRowId(id.to_owned())),
        name: None,
        platform: None,
        added_at_us: None,
        this_device: device.is_some(),
        compared: false,
    };

    let this = rows.name(key(mine, Some("dev_a"), None));
    let approved = rows.name(key(other, None, Some("dev_c")));
    let removed = rows.name(key(gone, None, None));
    let signed_out = rows.name(key(gone, None, Some("dev_c")));

    assert_eq!(this.name.as_deref(), Some("Lab (a)"));
    assert_eq!(this.platform.as_deref(), Some("macos"));
    assert_eq!(approved.device, Some(DeviceRowId("dev_b".to_owned())));
    assert_eq!(approved.name.as_deref(), Some("Lab (b)"));
    assert_eq!((removed.device, removed.name), (None, None));
    assert_eq!(
        (signed_out.device, signed_out.name.as_deref()),
        (None, Some("Lab (c)")),
        "a key device that waits to be removed is named by the row that asked for it, and keeps no row"
    );
}

// E2E F32: g read h's row before removing it. The removal review reads the rows again with h's gone, and still names
// h's key devices as the Devices list did: the one h held by that row, and the one from before h's sign-out by the row
// that asked for it. Neither gets a row back, so both still read as removed.
#[test]
fn a_key_device_whose_row_was_removed_keeps_the_name_the_engine_read_before() {
    use tablepro_keys::encoding::KeyDeviceId;
    use tablepro_sync::api::key_flows::AccountDevice;

    let (mine, held, before_sign_out) = (
        KeyDeviceId(Uuid::from_u128(1)),
        KeyDeviceId(Uuid::from_u128(2)),
        KeyDeviceId(Uuid::from_u128(3)),
    );
    let row = |id: &str, name: &str, key_device: KeyDeviceId| tablepro_account::Device {
        id: id.to_owned(),
        machine_id: "0".repeat(64),
        platform: "macos".to_owned(),
        name: name.to_owned(),
        app_version: "1.0.0".to_owned(),
        os_version: "26.1".to_owned(),
        last_seen_at: chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
        licensed_at: None,
        offline_until: None,
        key_device: Some(key_device.to_wire()),
        this_device: false,
    };
    let key = |key_device, requested_by: Option<&str>| AccountDevice {
        key_device,
        device: None,
        requested_by: requested_by.map(|id| DeviceRowId(id.to_owned())),
        name: None,
        platform: None,
        added_at_us: None,
        this_device: false,
        compared: true,
    };
    let seen = super::SeenRows::default();
    let before = seen.with(super::DeviceRows::of(vec![
        row("dev_g", "Lab (g)", mine),
        row("dev_h", "Lab (h)", held),
    ]));
    let listed_before = before.name(key(held, None));

    let after = seen.with(super::DeviceRows::of(vec![row("dev_g", "Lab (g)", mine)]));
    let held_after = after.name(key(held, None));
    let older_after = after.name(key(before_sign_out, Some("dev_h")));
    let unseen = super::SeenRows::default()
        .with(super::DeviceRows::of(vec![row("dev_g", "Lab (g)", mine)]))
        .name(key(held, None));

    assert_eq!(
        (listed_before.device.clone(), listed_before.name.as_deref()),
        (Some(DeviceRowId("dev_h".to_owned())), Some("Lab (h)"))
    );
    assert_eq!((held_after.device, held_after.name.as_deref()), (None, Some("Lab (h)")));
    assert_eq!(
        (older_after.device, older_after.name.as_deref()),
        (None, Some("Lab (h)"))
    );
    assert_eq!((unseen.device, unseen.name), (None, None));
}

// A new device's request is named by the row that wrote it, as the server serves it beside the request; its key device
// is on no row yet. A request served with no row stays unnamed.
#[test]
fn an_approval_request_takes_the_name_and_platform_of_the_row_that_wrote_it() {
    use tablepro_keys::encoding::RequestId;
    use tablepro_sync::api::key_flows::ApprovalRequest;

    let rows = super::DeviceRows::of(vec![tablepro_account::Device {
        id: "dev_n".to_owned(),
        machine_id: "0".repeat(64),
        platform: "macos".to_owned(),
        name: "Lab (n)".to_owned(),
        app_version: "1.0.0".to_owned(),
        os_version: "26.1".to_owned(),
        last_seen_at: chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
        licensed_at: None,
        offline_until: None,
        key_device: None,
        this_device: false,
    }]);
    let request = |device: Option<&str>| ApprovalRequest {
        request: RequestId(Uuid::from_u128(7)),
        device: device.map(|id| DeviceRowId(id.to_owned())),
        device_name: None,
        platform: None,
        requested_at_us: 0,
        expires_at_us: 600_000_000,
    };

    let named = rows.name_request(request(Some("dev_n")));
    let unknown = rows.name_request(request(Some("dev_gone")));
    let unwritten = rows.name_request(request(None));

    assert_eq!(named.device_name.as_deref(), Some("Lab (n)"));
    assert_eq!(named.platform.as_deref(), Some("macos"));
    assert_eq!((unknown.device_name, unknown.platform), (None, None));
    assert_eq!((unwritten.device_name, unwritten.platform), (None, None));
}

// A second scope of a team is in no profile and has no members of its own on the server.
#[test]
fn a_second_scope_of_a_team_takes_its_own_name_and_the_people_of_the_team() {
    use tablepro_keys::encoding::TeamId;
    use tablepro_sync::api::ScopeName;
    use tablepro_sync::api::state::TeamScopeRow;

    let (acme, finance, unnamed) = (
        TeamId(Uuid::from_u128(1)),
        TeamId(Uuid::from_u128(2)),
        TeamId(Uuid::from_u128(3)),
    );
    let row = |scope, team, name: Option<&str>| TeamScopeRow {
        scope: ScopeName::Team(scope),
        team,
        name: name.map(str::to_owned),
    };
    let scopes = [
        row(acme, None, Some("Not the profile's")),
        row(finance, Some(acme), Some("Finance")),
    ];
    let mut names = super::Names::default();
    names.teams.insert(acme, "Acme".to_owned());

    names.name_scopes(&scopes);

    assert_eq!(names.team(acme).as_deref(), Some("Acme"));
    assert_eq!(names.team(finance).as_deref(), Some("Finance"));
    assert_eq!(names.team(unnamed), None);
    assert_eq!(super::owning_team(&scopes, finance), acme);
    assert_eq!(super::owning_team(&scopes, acme), acme);
    assert_eq!(super::owning_team(&scopes, unnamed), unnamed);
}

// A role a newer server gives, and an id that doesn't parse, leave the rest of the list as it is.
#[test]
fn a_team_s_list_gives_each_role_and_seat_and_an_unread_one_is_no_empty_team() {
    use tablepro_account::TeamMember;
    use tablepro_keys::encoding::{AccountId, TeamId};
    use tablepro_sync::api::ids::typeid;
    use tablepro_sync::api::scopes::Role;

    use super::TeamPerson;

    let (acme, empty, unread) = (
        TeamId(Uuid::from_u128(1)),
        TeamId(Uuid::from_u128(2)),
        TeamId(Uuid::from_u128(3)),
    );
    let (ana, bo) = (AccountId(Uuid::from_u128(4)), AccountId(Uuid::from_u128(5)));
    let member = |account_id: String, role: &str, has_seat| TeamMember {
        account_id,
        email: "someone@example.com".to_owned(),
        name: None,
        role: role.to_owned(),
        has_seat,
    };
    let mut names = super::Names::default();

    names.list_members(
        acme,
        vec![
            member(typeid("acct_", ana.0), "editor", true),
            member("acct_?".to_owned(), "member", true),
            member(typeid("acct_", bo.0), "billing", false),
        ],
    );
    names.list_members(empty, Vec::new());

    assert_eq!(
        names.members(acme),
        Some(
            &[
                TeamPerson {
                    account: ana,
                    role: Some(Role::Editor),
                    has_seat: true,
                },
                TeamPerson {
                    account: bo,
                    role: None,
                    has_seat: false,
                },
            ][..]
        )
    );
    assert_eq!(names.person(acme, bo).email.as_deref(), Some("someone@example.com"));
    assert_eq!(names.members(empty), Some(&[][..]));
    assert_eq!(names.members(unread), None);
}
