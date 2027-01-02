# Every named class must have failures against the old behaviour. Prints what failed and why.
import json, subprocess, sys
bundle, classes = sys.argv[1], sys.argv[2:]
tree = json.loads(subprocess.check_output(
    ["xcrun", "xcresulttool", "get", "test-results", "tests", "--path", bundle, "--compact"]))
seen = {c: [0, 0] for c in classes}
def messages(node):
    for child in node.get("children", []):
        if child.get("nodeType") == "Failure Message":
            yield child.get("name", "")
        yield from messages(child)
def walk(node):
    if node.get("nodeType") == "Test Case":
        parts = node.get("nodeIdentifier", "").split("/")
        owner = next((part for part in parts if part in seen), None)
        if owner:
            failed = node.get("result") == "Failed"
            seen[owner][0 if failed else 1] += 1
            if failed:
                print(f"RED {owner}: {node['name']}")
                for m in list(messages(node))[:4]:
                    print("     ", m[:300])
        return
    for child in node.get("children", []):
        walk(child)
for node in tree["testNodes"]:
    walk(node)
for c, (failed, passed) in seen.items():
    print(f"{c}: {failed} failed, {passed} passed")
sys.exit(1 if any(failed == 0 for failed, _ in seen.values()) else 0)
