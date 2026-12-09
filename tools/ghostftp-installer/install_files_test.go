package main

import (
	"os"
	"path/filepath"
	"testing"
)

func TestStageInstallerFilePreservesExistingFiles(t *testing.T) {
	dir := t.TempDir()
	for _, name := range []string{".ghostftp-write-test", "GhostFTP.exe.new", "GhostFTP.exe.previous"} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte("user data"), 0600); err != nil {
			t.Fatal(err)
		}
	}
	for _, pattern := range []string{".ghostftp-write-test-*", "GhostFTP.exe.new-*"} {
		a, err := stageInstallerFile(dir, pattern, []byte("payload"), 0600)
		if err != nil {
			t.Fatal(err)
		}
		b, err := stageInstallerFile(dir, pattern, []byte("second"), 0600)
		if err != nil {
			t.Fatal(err)
		}
		if a == b {
			t.Fatal("staging names collided")
		}
		actual, err := os.ReadFile(a)
		if err != nil || string(actual) != "payload" {
			t.Fatalf("staging payload: %q, %v", actual, err)
		}
		for _, name := range []string{a, b} {
			if err := os.Remove(name); err != nil {
				t.Fatal(err)
			}
		}
	}
	for _, name := range []string{".ghostftp-write-test", "GhostFTP.exe.new", "GhostFTP.exe.previous"} {
		actual, err := os.ReadFile(filepath.Join(dir, name))
		if err != nil || string(actual) != "user data" {
			t.Fatalf("existing file %s changed: %q, %v", name, actual, err)
		}
	}
	entries, err := os.ReadDir(dir)
	if err != nil || len(entries) != 3 {
		t.Fatalf("unexpected staging residue: %v, %v", entries, err)
	}
}
