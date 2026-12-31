// Single-inbound adapter for the existing Go cores. No config file watcher.
package main

import (
	"encoding/json"
	"fmt"
	"os"
	"os/signal"
	"syscall"

	"github.com/Sakawat-hossain/V2bX/api/panel"
	"github.com/Sakawat-hossain/V2bX/conf"
	"github.com/Sakawat-hossain/V2bX/core"
	_ "github.com/Sakawat-hossain/V2bX/core/imports"
	"github.com/Sakawat-hossain/V2bX/limiter"
	"github.com/Sakawat-hossain/V2bX/node"
)

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}

func run() error {
	var input struct {
		Core  conf.CoreConfig
		Node  conf.NodeConfig
		Panel json.RawMessage
	}
	if err := json.NewDecoder(os.Stdin).Decode(&input); err != nil {
		return err
	}
	client, err := panel.New(&input.Node.ApiConfig)
	if err != nil {
		return err
	}
	defer client.Close()
	info, err := client.DecodeNode(input.Panel)
	if err != nil {
		return err
	}
	limiter.Init()
	engine, err := core.NewCore([]conf.CoreConfig{input.Core})
	if err != nil {
		return err
	}
	if err := engine.Start(); err != nil {
		return err
	}
	defer engine.Close()
	controller := node.NewController(engine, client, &input.Node)
	if err := controller.StartManaged(info); err != nil {
		return err
	}
	defer controller.Close()
	stop := make(chan os.Signal, 1)
	signal.Notify(stop, syscall.SIGINT, syscall.SIGTERM)
	fmt.Println("V2BX_READY")
	<-stop
	return nil
}
