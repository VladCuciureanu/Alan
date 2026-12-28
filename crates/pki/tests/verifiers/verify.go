package main

import (
	"bufio"
	"crypto/tls"
	"crypto/x509"
	"encoding/pem"
	"fmt"
	"os"
	"strings"
)

func read(name string) (certs []*x509.Certificate, err error) {
	data, err := os.ReadFile(name)
	for err == nil {
		var block *pem.Block
		if block, data = pem.Decode(data); block == nil {
			return
		}
		var cert *x509.Certificate
		cert, err = x509.ParseCertificate(block.Bytes)
		certs = append(certs, cert)
	}
	return
}

func verify(name, host, purpose string) error {
	options := x509.VerifyOptions{Roots: x509.NewCertPool(), Intermediates: x509.NewCertPool(), DNSName: host}
	if strings.Contains(host, ":") {
		options.DNSName = "[" + host + "]"
	}
	if purpose == "code" {
		options.DNSName = ""
		options.KeyUsages = []x509.ExtKeyUsage{x509.ExtKeyUsageCodeSigning}
	}
	for file, pool := range map[string]*x509.CertPool{"root": options.Roots, "chain": options.Intermediates} {
		certs, err := read(name + "." + file + ".pem")
		if err != nil {
			return err
		}
		for _, cert := range certs {
			pool.AddCert(cert)
		}
	}
	leaf, err := read(name + ".leaf.pem")
	if err != nil {
		return err
	}
	_, err = leaf[0].Verify(options)
	return err
}

func main() {
	// Servers written in Go, such as Traefik, take the combined file for both settings.
	server := "ca/ok-short/server.pem"
	if pair, err := tls.LoadX509KeyPair(server, server); err == nil && len(pair.Certificate) == 2 {
		fmt.Println("go server-file accept")
	}
	file, err := os.Open("cases.txt")
	if err != nil {
		panic(err)
	}
	for lines := bufio.NewScanner(file); lines.Scan(); {
		f := strings.Fields(lines.Text())
		if err := verify(f[0], f[1], f[2]); err != nil {
			fmt.Println("go", f[0], "refuse", err)
		} else {
			fmt.Println("go", f[0], "accept")
		}
	}
}
